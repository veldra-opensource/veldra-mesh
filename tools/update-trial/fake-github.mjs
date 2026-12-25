// Fake GitHub for the local update trial (see README.md): serves one
// Release, made by prepare.mjs, the way api.github.com and github.com do.
// A trial build of veldrad (feature `update-trial`) reads it through
// VELDRA_TRIAL_GITHUB=http://<host>:<port>. Nothing else is served.
//
// Usage: node fake-github.mjs <release folder> <port> [host]
// The folder holds release.json ({ tag, files }) and the files it lists.
// Every request is logged on stdout, so the trial can check what was asked.
import { createServer } from 'node:http';
import { readFileSync, statSync, createReadStream } from 'node:fs';
import { join, basename } from 'node:path';

const REPO = 'veldra-opensource/veldra-mesh';
const [dir, portText, host = '127.0.0.1'] = process.argv.slice(2);
const port = Number(portText);
if (!dir || !Number.isInteger(port) || port <= 0) {
    console.error('usage: fake-github.mjs <release folder> <port> [host]');
    process.exit(2);
}
const release = JSON.parse(readFileSync(join(dir, 'release.json'), 'utf8'));
const base = process.env.FAKE_GITHUB_URL || `http://${host}:${port}`;
const api = () => ({
    tag_name: release.tag,
    name: release.name ?? release.tag,
    published_at: new Date().toISOString(),
    draft: false,
    prerelease: false,
    assets: release.files.map((name) => ({
        name,
        size: statSync(join(dir, name)).size,
        browser_download_url: `${base}/${REPO}/releases/download/${release.tag}/${name}`,
    })),
});
const json = (res, value) => {
    const body = JSON.stringify(value);
    res.writeHead(200, { 'content-type': 'application/json', 'content-length': Buffer.byteLength(body) });
    res.end(body);
};

createServer((req, res) => {
    const path = new URL(req.url, 'http://x').pathname;
    console.log(`${new Date().toISOString()} ${req.method} ${req.url}`);
    if (req.method !== 'GET') { res.writeHead(405); return res.end(); }
    if (path === `/api/repos/${REPO}`) return json(res, { full_name: REPO });
    if (path === `/api/repos/${REPO}/releases/latest`) {
        // Like GitHub: a server-only Release is never "latest".
        if (release.tag.startsWith('serveur-v')) { res.writeHead(404); return res.end(); }
        return json(res, api());
    }
    if (path === `/api/repos/${REPO}/releases`) return json(res, [api()]);
    const prefix = `/${REPO}/releases/download/${release.tag}/`;
    if (path.startsWith(prefix)) {
        const name = basename(path.slice(prefix.length));
        if (release.files.includes(name)) {
            const file = join(dir, name);
            res.writeHead(200, { 'content-type': 'application/octet-stream', 'content-length': statSync(file).size });
            return createReadStream(file).pipe(res);
        }
    }
    res.writeHead(404);
    res.end();
}).listen(port, host, () => console.log(`fake GitHub on ${base} (${release.tag}, ${release.files.length} files)`));
