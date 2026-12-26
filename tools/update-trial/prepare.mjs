// Makes the Release of the local update trial (see README.md), with the real
// publishing scripts (outils/github/manifeste-maj.mjs and signer-maj.mjs) and
// a throwaway key made here: the trial never sees the real publishing key.
//
// The private key is never written anywhere: it lives only in this process.
// The public key goes to <out>/trial-key.pub; the trial build trusts it
// through VELDRA_TRIAL_RELEASE_KEYS.
//
// Usage: node prepare.mjs <app|server> <platform> <out> <veldrad> <binary>…
//   app:    Release vX.Y.Z with maj-signee.json (what the application takes);
//   server: Release serveur-vX.Y.Z with maj-serveur-signee.json (Docker/NAS).
// Run from the repository (the scripts read the git commit).
import { createPrivateKey, createPublicKey, randomBytes } from 'node:crypto';
import { execFileSync } from 'node:child_process';
import { mkdirSync, readdirSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';

const [kind, platform, out, ...binaries] = process.argv.slice(2);
if (!['app', 'server'].includes(kind) || !platform || !out || binaries.length < 2) {
    console.error('usage: prepare.mjs <app|server> <platform> <out> <veldrad> <binary>…');
    process.exit(2);
}
mkdirSync(out, { recursive: true });
const seed = randomBytes(32);
const der = Buffer.concat([Buffer.from('302e020100300506032b657004220420', 'hex'), seed]);
const spki = createPublicKey(createPrivateKey({ key: der, format: 'der', type: 'pkcs8' }))
    .export({ format: 'der', type: 'spki' });
const pub = spki.subarray(spki.length - 32).toString('hex');
const pubFile = join(out, 'trial-key.pub');
writeFileSync(pubFile, `# Throwaway key of the local update trial (tools/update-trial)\n${pub}\n`);

const tools = new URL('../../outils/github/', import.meta.url);
const run = (script, args, env = {}) =>
    execFileSync(process.execPath, [fileURLToPath(new URL(script, tools)), ...args], {
        stdio: ['ignore', 'inherit', 'inherit'],
        env: { ...process.env, ...env },
    });
run('manifeste-maj.mjs', [platform, out, ...binaries]);
const signed = kind === 'server' ? 'maj-serveur-signee.json' : 'maj-signee.json';
run('signer-maj.mjs', [out, pubFile], { CLE_SIGNATURE_MAJ: seed.toString('hex'), FICHE_SIGNEE: signed });
seed.fill(0);

const tag = kind === 'server' ? 'serveur-v9.9.9' : 'v9.9.9';
const files = readdirSync(out).filter((n) => n === signed || n.startsWith(`maj-${platform}-`));
writeFileSync(join(out, 'release.json'), JSON.stringify({ tag, name: `Update trial ${tag}`, files }, null, 2) + '\n');
console.log(`trial Release ${tag}: ${files.join(', ')}`);
console.log(`VELDRA_TRIAL_RELEASE_KEYS=${pub}`);
