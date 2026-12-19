// Static server for the Playwright suite (#852).
//
// Serves a directory (default: the repository root, so /explorer/index.html
// resolves) with the same security headers the API sends for the explorer in
// crates/lumenqraph-api/src/routes/mod.rs. With them, a CSP violation such as an
// inline event handler fails the tests instead of only breaking in production.
// Keep HEADERS in step with that file.
//
// Usage: node scripts/serve.mjs [root] [port]
import http from 'node:http';
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const here = path.dirname(fileURLToPath(import.meta.url));
const root = path.resolve(process.argv[2] ?? path.join(here, '..', '..'));
const port = Number(process.argv[3] ?? process.env.PORT ?? 8080);

const HEADERS = {
  'Content-Security-Policy':
    "default-src 'self'; script-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data: https:; font-src 'self' data:; connect-src 'self'",
  'X-Content-Type-Options': 'nosniff',
  'X-Frame-Options': 'DENY',
  'Cache-Control': 'no-cache',
};

const TYPES = {
  '.html': 'text/html; charset=utf-8',
  '.js': 'text/javascript; charset=utf-8',
  '.mjs': 'text/javascript; charset=utf-8',
  '.css': 'text/css; charset=utf-8',
  '.json': 'application/json',
  '.svg': 'image/svg+xml',
  '.png': 'image/png',
  '.ico': 'image/x-icon',
};

const server = http.createServer((req, res) => {
  let pathname;
  try {
    pathname = decodeURIComponent(new URL(req.url ?? '/', 'http://localhost').pathname);
  } catch {
    res.writeHead(400, HEADERS).end('bad request');
    return;
  }
  let file = path.resolve(root, '.' + pathname);
  // Never serve anything outside root.
  if (file !== root && !file.startsWith(root + path.sep)) {
    res.writeHead(403, HEADERS).end('forbidden');
    return;
  }
  if (fs.existsSync(file) && fs.statSync(file).isDirectory()) file = path.join(file, 'index.html');
  fs.readFile(file, (err, body) => {
    if (err) {
      res.writeHead(404, { ...HEADERS, 'Content-Type': 'text/plain; charset=utf-8' }).end('not found');
      return;
    }
    const type = TYPES[path.extname(file).toLowerCase()] ?? 'application/octet-stream';
    res.writeHead(200, { ...HEADERS, 'Content-Type': type }).end(req.method === 'HEAD' ? undefined : body);
  });
});

server.listen(port, () => {
  console.log(`Serving ${root} on http://localhost:${port} with the API's explorer headers`);
});
