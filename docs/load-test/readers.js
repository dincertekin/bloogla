// Realistic readers: open a page, read for a while, move on.
// MODE=capacity → no reading time, a steady RATE of requests per second.
// MODE=readers  → readers arrive in STAGES and read 10–40 s per page.
// slugs.txt and tags.txt list the site's posts and tags, one per line
// (see docs/performance.md).
import http from 'k6/http';
import { check, sleep } from 'k6';

const BASE = __ENV.BASE || 'http://bloogla:8080';
const MODE = __ENV.MODE || 'readers';
const slugs = open('./slugs.txt').trim().split('\n');
const tags = open('./tags.txt').trim().split('\n');
const words = ['coffee', 'river', 'garden', 'bread', 'autumn', 'market', 'window'];

function pick(list) { return list[Math.floor(Math.random() * list.length)]; }

// Share of traffic per page type, roughly what a blog's logs look like:
// most visits land on a post from search or a link.
function nextUrl() {
  const r = Math.random();
  if (r < 0.62) return `/post/${pick(slugs)}`;
  if (r < 0.77) return '/';
  if (r < 0.85) return `/tag/${pick(tags)}`;
  if (r < 0.89) return `/blog?page=${1 + Math.floor(Math.random() * 20)}`;
  if (r < 0.92) return '/archive';
  if (r < 0.95) return '/rss.xml';
  if (r < 0.975) return `/search?q=${pick(words)}`;
  return pick(['/about', '/now', '/sitemap.xml']);
}

const params = {
  headers: {
    'User-Agent': 'Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 Chrome/130 Safari/537.36',
    'Accept-Encoding': 'gzip, br',
    'Accept': 'text/html',
  },
  timeout: '30s',
};

export const options = MODE === 'capacity'
  ? {
      scenarios: {
        capacity: {
          executor: 'constant-arrival-rate',
          rate: Number(__ENV.RATE || 100), timeUnit: '1s',
          duration: __ENV.DURATION || '60s',
          preAllocatedVUs: 200, maxVUs: 2000,
        },
      },
      summaryTrendStats: ['avg', 'med', 'p(95)', 'p(99)', 'max'],
    }
  : {
      scenarios: {
        readers: {
          executor: 'ramping-vus',
          startVUs: 0,
          stages: JSON.parse(__ENV.STAGES || '[{"duration":"2m","target":1000}]'),
          gracefulRampDown: '5s',
        },
      },
      summaryTrendStats: ['avg', 'med', 'p(95)', 'p(99)', 'max'],
    };

export default function () {
  const res = http.get(BASE + nextUrl(), params);
  check(res, { 'status 200': (r) => r.status === 200 });
  if (MODE !== 'capacity') sleep(10 + Math.random() * 30); // reading time
}
