/**
 * Seals a secret for the server's web page (a new password, the password of
 * a backup), so it never travels in clear: X25519 with the server's key, then
 * an HMAC-SHA256 stream and tag. Same computation as
 * `veldra_core::web_seal` (see there for the format). Plain JavaScript: the
 * page is served over HTTP, without WebCrypto.
 *
 * X25519 below follows TweetNaCl (public domain): field elements as 16
 * limbs of 16 bits in a Float64Array.
 */
import { hex, hmac, utf8 } from './pbkdf2.js';

const gf = (init) => {
    const r = new Float64Array(16);
    if (init) for (let i = 0; i < init.length; i += 1) r[i] = init[i];
    return r;
};
const A121665 = gf([0xdb41, 1]);
const BASE = (() => {
    const b = new Uint8Array(32);
    b[0] = 9;
    return b;
})();

function car25519(o) {
    for (let i = 0; i < 16; i += 1) {
        o[i] += 65536;
        const c = Math.floor(o[i] / 65536);
        o[(i + 1) * (i < 15 ? 1 : 0)] += c - 1 + 37 * (c - 1) * (i === 15 ? 1 : 0);
        o[i] -= c * 65536;
    }
}

function sel25519(p, q, b) {
    const c = ~(b - 1);
    for (let i = 0; i < 16; i += 1) {
        const t = c & (p[i] ^ q[i]);
        p[i] ^= t;
        q[i] ^= t;
    }
}

function pack25519(o, n) {
    const m = gf();
    const t = gf();
    for (let i = 0; i < 16; i += 1) t[i] = n[i];
    car25519(t);
    car25519(t);
    car25519(t);
    for (let j = 0; j < 2; j += 1) {
        m[0] = t[0] - 0xffed;
        for (let i = 1; i < 15; i += 1) {
            m[i] = t[i] - 0xffff - ((m[i - 1] >> 16) & 1);
            m[i - 1] &= 0xffff;
        }
        m[15] = t[15] - 0x7fff - ((m[14] >> 16) & 1);
        const b = (m[15] >> 16) & 1;
        m[14] &= 0xffff;
        sel25519(t, m, 1 - b);
    }
    for (let i = 0; i < 16; i += 1) {
        o[2 * i] = t[i] & 0xff;
        o[2 * i + 1] = t[i] >> 8;
    }
}

function unpack25519(o, n) {
    for (let i = 0; i < 16; i += 1) o[i] = n[2 * i] + (n[2 * i + 1] << 8);
    o[15] &= 0x7fff;
}

function add(o, a, b) {
    for (let i = 0; i < 16; i += 1) o[i] = a[i] + b[i];
}

function sub(o, a, b) {
    for (let i = 0; i < 16; i += 1) o[i] = a[i] - b[i];
}

function mul(o, a, b) {
    const t = new Float64Array(31);
    for (let i = 0; i < 16; i += 1) {
        for (let j = 0; j < 16; j += 1) t[i + j] += a[i] * b[j];
    }
    for (let i = 0; i < 15; i += 1) t[i] += 38 * t[i + 16];
    for (let i = 0; i < 16; i += 1) o[i] = t[i];
    car25519(o);
    car25519(o);
}

function inv25519(o, i) {
    const c = gf();
    for (let a = 0; a < 16; a += 1) c[a] = i[a];
    for (let a = 253; a >= 0; a -= 1) {
        mul(c, c, c);
        if (a !== 2 && a !== 4) mul(c, c, i);
    }
    for (let a = 0; a < 16; a += 1) o[a] = c[a];
}

/** X25519: scalar `n` (32 bytes) times point `p` (32 bytes). */
export function x25519(n, p) {
    const z = new Uint8Array(n);
    z[31] = (z[31] & 127) | 64;
    z[0] &= 248;
    const x = new Float64Array(80);
    unpack25519(x, p);
    const a = gf();
    const b = gf();
    const c = gf();
    const d = gf();
    const e = gf();
    const f = gf();
    for (let i = 0; i < 16; i += 1) {
        b[i] = x[i];
        d[i] = 0;
        a[i] = 0;
        c[i] = 0;
    }
    a[0] = 1;
    d[0] = 1;
    for (let i = 254; i >= 0; i -= 1) {
        const r = (z[i >>> 3] >>> (i & 7)) & 1;
        sel25519(a, b, r);
        sel25519(c, d, r);
        add(e, a, c);
        sub(a, a, c);
        add(c, b, d);
        sub(b, b, d);
        mul(d, e, e);
        mul(f, a, a);
        mul(a, c, a);
        mul(c, b, e);
        add(e, a, c);
        sub(a, a, c);
        mul(b, a, a);
        sub(c, d, f);
        mul(a, c, A121665);
        add(a, a, d);
        mul(c, c, a);
        mul(a, d, f);
        mul(d, b, x);
        mul(b, e, e);
        sel25519(a, b, r);
        sel25519(c, d, r);
    }
    for (let i = 0; i < 16; i += 1) {
        x[i + 16] = a[i];
        x[i + 32] = c[i];
        x[i + 48] = b[i];
        x[i + 64] = d[i];
    }
    const x32 = x.subarray(32);
    const x16 = x.subarray(16);
    inv25519(x32, x32);
    mul(x16, x16, x32);
    const q = new Uint8Array(32);
    pack25519(q, x16);
    return q;
}

export const x25519Base = (n) => x25519(n, BASE);

const concat = (...parts) => {
    const out = new Uint8Array(parts.reduce((n, p) => n + p.length, 0));
    let at = 0;
    for (const p of parts) {
        out.set(p, at);
        at += p.length;
    }
    return out;
};

function random(n) {
    const out = new Uint8Array(n);
    crypto.getRandomValues(out);
    return out;
}

/** Seals `plain` (bytes) for the server key `server` (32 bytes), with the given browser key and nonce. */
export function sealWith(secret, nonce, server, plain) {
    const mine = x25519Base(secret);
    const shared = x25519(secret, server);
    const k = hmac(shared, concat(utf8('veldra-web-seal-v1'), mine, server));
    const kEnc = hmac(k, utf8('enc'));
    const kMac = hmac(k, utf8('mac'));
    const data = new Uint8Array(plain.length);
    for (let i = 0; i * 32 < plain.length; i += 1) {
        const counter = new Uint8Array([(i >>> 24) & 255, (i >>> 16) & 255, (i >>> 8) & 255, i & 255]);
        const stream = hmac(kEnc, concat(nonce, counter));
        for (let j = 0; j < 32 && i * 32 + j < plain.length; j += 1) data[i * 32 + j] = plain[i * 32 + j] ^ stream[j];
    }
    const tag = hmac(kMac, concat(nonce, data));
    return { key: hex(mine), nonce: hex(nonce), data: hex(data), tag: hex(tag) };
}

/** Seals a JSON value for the server key (hexadecimal). */
export function sealJson(serverHex, value) {
    const server = new Uint8Array((serverHex.match(/../g) ?? []).map((h) => Number.parseInt(h, 16)));
    if (server.length !== 32) throw new Error('server key');
    return sealWith(random(32), random(16), server, utf8(JSON.stringify(value)));
}
