//! Settings → Email: letting readers get new posts by email, and the
//! list of people who subscribed. Admins only. The form under posts is in
//! `handlers/site/subscribe.rs`, sending in `services/subscriptions.rs`.

use axum::extract::{Extension, Multipart, Path, State};
use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum_extra::extract::Form;
use serde::Deserialize;

use super::{UploadError, alert};
use crate::app::models::CurrentUser;
use crate::app::security::log_event;
use crate::app::state::AppState;
use crate::content::text::display_date;
use crate::db::{settings, subscribers};
use crate::services::subscriber_list;

/// People shown in the list; the rest are in the download.
const SHOWN: usize = 500;

/// What the Subscribers tab shows.
pub struct SubscribersCard {
    pub on: bool,
    /// Email is set up (subscriptions need it).
    pub email_ready: bool,
    /// Everyone who confirmed, and the newest of them.
    pub total: i64,
    pub rows: Vec<SubscriberRow>,
}

/// Someone on the list.
pub struct SubscriberRow {
    pub id: i64,
    pub email: String,
    /// The day they confirmed.
    pub since: String,
}

impl SubscribersCard {
    pub async fn load(state: &AppState, site: &settings::Settings, me: &CurrentUser) -> Self {
        let everyone = subscribers::list_confirmed(&state.pool).await;
        let total = everyone.len() as i64;
        let rows = everyone
            .into_iter()
            .take(SHOWN)
            .map(|subscriber| SubscriberRow {
                id: subscriber.id,
                since: display_date(me.lang, site.timezone, &subscriber.confirmed_at),
                email: subscriber.email,
            })
            .collect();
        SubscribersCard {
            on: site.subscriptions_on,
            email_ready: crate::services::email::smtp_settings(state).await.is_some(),
            total,
            rows,
        }
    }

    /// Whether some people aren't in the list for lack of room.
    pub fn is_cut(&self) -> bool {
        self.total > self.rows.len() as i64
    }
}

#[derive(Deserialize)]
pub struct SubscribersForm {
    subscriptions_on: Option<String>,
}

/// POST /admin/settings/subscribers -> Turn the subscribe form on or off.
pub async fn save_settings(
    State(state): State<AppState>,
    Extension(me): Extension<CurrentUser>,
    Form(form): Form<SubscribersForm>,
) -> Response {
    let on = form.subscriptions_on.is_some();
    if on
        && crate::services::email::smtp_settings(&state)
            .await
            .is_none()
    {
        return (
            StatusCode::UNPROCESSABLE_ENTITY,
            alert(
                me.lang,
                "error",
                "Set up email first: new posts are sent from it.",
            ),
        )
            .into_response();
    }
    match settings::save(&state.pool, &[("subscriptions_on", on.to_string())]).await {
        Ok(()) => alert(me.lang, "success", "Saved."),
        Err(e) => {
            tracing::error!("Failed to save subscription settings: {e}");
            alert(
                me.lang,
                "error",
                "Couldn't save your changes. Please try again.",
            )
        }
    }
}

/// GET /admin/subscribers.csv -> Everyone who confirmed, as a file.
pub async fn export(
    State(state): State<AppState>,
    Extension(me): Extension<CurrentUser>,
) -> Response {
    let everyone = subscribers::list_confirmed(&state.pool).await;
    let rows = everyone
        .iter()
        .map(|person| (person.email.as_str(), person.confirmed_at.as_str()));
    let csv = subscriber_list::write(rows);
    log_event("subscribers_exported", &[("user", &me.email)]);
    (
        [
            (header::CONTENT_TYPE, "text/csv; charset=utf-8"),
            (
                header::CONTENT_DISPOSITION,
                "attachment; filename=\"subscribers.csv\"",
            ),
            (header::CACHE_CONTROL, "no-store"),
        ],
        csv,
    )
        .into_response()
}

/// POST /admin/subscribers/import -> Add the addresses in a file.
pub async fn import(
    State(state): State<AppState>,
    Extension(me): Extension<CurrentUser>,
    multipart: Multipart,
) -> Response {
    let refuse = |message: &str| {
        let answer = alert(me.lang, "error", message);
        (StatusCode::UNPROCESSABLE_ENTITY, answer).into_response()
    };
    let name = format!("subscribers-{}.csv", crate::app::security::random_hex(8));
    let file = state.config.folder.join("data").join(name);
    let received =
        super::save_upload(multipart, "file", &file, subscriber_list::MAX_FILE_BYTES).await;
    let contents = tokio::fs::read(&file).await.unwrap_or_default();
    let _ = tokio::fs::remove_file(&file).await;
    match received {
        Ok(()) => {}
        Err(UploadError::TooLarge) => {
            return refuse("The file is too large (the limit is 10 MB).");
        }
        Err(UploadError::NoSpace) => {
            return refuse("There isn't enough free disk space on the server to read this file.");
        }
        Err(UploadError::Interrupted | UploadError::Missing) => {
            return refuse("The upload didn't finish. Please try again.");
        }
    }

    let emails = subscriber_list::read(&String::from_utf8_lossy(&contents));
    if emails.is_empty() {
        return refuse(
            "No email addresses were found in this file. Choose a .csv file, or a text file with one address on each line.",
        );
    }
    match subscribers::import(&state.pool, &emails).await {
        Ok(added) => {
            let count = added.to_string();
            log_event(
                "subscribers_imported",
                &[("user", &me.email), ("added", &count)],
            );
            let message = me.count(
                added as i64,
                "{n} new subscriber added.",
                "{n} new subscribers added.",
            );
            // The page is loaded again, to show them in the list.
            (
                [("HX-Trigger", "reload-page")],
                alert(me.lang, "success", &message),
            )
                .into_response()
        }
        Err(e) => {
            tracing::error!("Failed to import subscribers: {e}");
            refuse("Couldn't save your changes. Please try again.")
        }
    }
}

/// DELETE /admin/subscribers/:id -> Take someone off the list.
pub async fn delete(
    State(state): State<AppState>,
    Extension(me): Extension<CurrentUser>,
    Path(id): Path<i64>,
) -> StatusCode {
    match subscribers::delete(&state.pool, id).await {
        Ok(true) => {
            log_event("subscriber_removed", &[("user", &me.email)]);
            StatusCode::OK
        }
        Ok(false) => StatusCode::NOT_FOUND,
        Err(e) => {
            tracing::error!("Failed to remove a subscriber: {e}");
            StatusCode::INTERNAL_SERVER_ERROR
        }
    }
}
