//! Subscribers as a CSV file (Settings → Subscribers): writing the list out,
//! and reading one from another newsletter service or a spreadsheet.

/// The largest file read (hundreds of thousands of addresses).
pub const MAX_FILE_BYTES: u64 = 10 * 1024 * 1024;

/// The list as CSV: each address and the day it was confirmed.
pub fn write<'a>(subscribers: impl Iterator<Item = (&'a str, &'a str)>) -> String {
    let mut csv = String::from("email,subscribed_at\r\n");
    for (email, since) in subscribers {
        // Readers type these addresses. A spreadsheet runs a cell that starts
        // with = + - or @ as a formula, and the ' stops that. (`read` takes
        // it off again.)
        let guard = if email.starts_with(['=', '+', '-', '@']) {
            "'"
        } else {
            ""
        };
        let email = email.replace('"', "\"\"");
        csv.push_str(&format!("\"{guard}{email}\",{since}\r\n"));
    }
    csv
}

/// The addresses in a CSV file, or in plain text with one on each line.
/// Every service names its columns differently, so the first value on a line
/// that looks like an address is taken. Lines about someone who left the
/// list (as Ghost and Substack mark them) are skipped.
pub fn read(text: &str) -> Vec<String> {
    let rows = rows(text);
    let header: Vec<String> = rows
        .first()
        .map(|row| row.iter().map(|name| name.to_lowercase()).collect())
        .unwrap_or_default();
    let left = |row: &[String]| {
        row.iter().zip(&header).any(|(value, name)| {
            matches!(
                (name.as_str(), value.to_lowercase().as_str()),
                ("subscribed_to_emails", "false") | ("email_disabled", "true")
            )
        })
    };
    rows.iter()
        .filter(|row| !left(row))
        .filter_map(|row| {
            row.iter()
                .map(|value| value.strip_prefix('\'').unwrap_or(value))
                .find(|value| is_address(value))
                .map(str::to_string)
        })
        .collect()
}

/// Whether `text` could be an email address. Only the email itself can
/// really tell; this catches slips.
pub fn is_address(text: &str) -> bool {
    (3..=200).contains(&text.len())
        && !text.contains(char::is_whitespace)
        && text
            .split_once('@')
            .is_some_and(|(name, domain)| !name.is_empty() && !domain.is_empty())
}

/// Lines and their values, separated by commas, semicolons (Excel in many
/// languages) or tabs. A value in "quotes" may hold those too.
fn rows(text: &str) -> Vec<Vec<String>> {
    let mut rows = Vec::new();
    let mut row = Vec::new();
    let mut value = String::new();
    let mut quoted = false;
    // Some programs start the file with this invisible character.
    let mut characters = text.trim_start_matches('\u{feff}').chars().peekable();
    while let Some(c) = characters.next() {
        match c {
            // "" inside quotes is a quote.
            '"' if quoted && characters.peek() == Some(&'"') => {
                characters.next();
                value.push('"');
            }
            '"' => quoted = !quoted,
            ',' | ';' | '\t' if !quoted => row.push(std::mem::take(&mut value).trim().to_string()),
            '\n' | '\r' if !quoted => {
                row.push(std::mem::take(&mut value).trim().to_string());
                rows.push(std::mem::take(&mut row));
            }
            _ => value.push(c),
        }
    }
    row.push(value.trim().to_string());
    rows.push(row);
    rows
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_lists_from_other_services() {
        // Mailchimp, a semicolon file from Excel, and plain lines.
        let mailchimp =
            "Email Address,First Name\n\"ada@example.com\",\"Ada, \"\"the first\"\"\"\n";
        assert_eq!(read(mailchimp), ["ada@example.com"]);
        assert_eq!(
            read("\u{feff}Ad;E-posta\r\nAyşe;ayse@example.com\r\n"),
            ["ayse@example.com"]
        );
        assert_eq!(
            read("a@example.com\nb@example.com"),
            ["a@example.com", "b@example.com"]
        );
        assert!(read("Nothing here, really @ all").is_empty());
    }

    #[test]
    fn people_who_left_stay_out() {
        let ghost =
            "id,email,subscribed_to_emails\n1,in@example.com,true\n2,out@example.com,false\n";
        assert_eq!(read(ghost), ["in@example.com"]);
        let substack = "email,email_disabled\nin@example.com,false\nout@example.com,true\n";
        assert_eq!(read(substack), ["in@example.com"]);
    }

    #[test]
    fn a_written_list_reads_back_and_never_runs_as_a_formula() {
        let emails = [
            "ada@example.com",
            "=cmd|x@example.com",
            "\"a,b\"@example.com",
        ];
        let csv = write(emails.iter().map(|email| (*email, "2026-12-22 10:00:00")));
        assert!(csv.contains("\"'=cmd|x@example.com\""));
        assert_eq!(read(&csv), emails);
    }
}
