// Checks the browser side of the sealed messages to the server web page
// (js/web/seal.js) against `veldra_core::web_seal`.
// Run: node app/ui/tests/web-seal.mjs
import assert from 'node:assert/strict';
import { fileURLToPath } from 'node:url';
import { dirname, join } from 'node:path';

const ui = join(dirname(fileURLToPath(import.meta.url)), '..');
const { x25519, x25519Base, sealWith } = await import(join(ui, 'js/web/seal.js'));
const { hex, fromHex, utf8 } = await import(join(ui, 'js/web/pbkdf2.js'));

// RFC 7748, section 5.2.
assert.equal(
    hex(x25519(fromHex('a546e36bf0527c9d3b16154b82465edd62144c0ac1fc5a18506a2244ba449ac4'),
        fromHex('e6db6867583030db3594c1a424b15f7c726624ec26b3353b10a903a6d0ab1c4c'))),
    'c3da55379de9c6908e94ea4df28d084f32eccf03491c71f754b4075577a28552',
);
// RFC 7748, section 6.1 (Alice's public key).
assert.equal(
    hex(x25519Base(fromHex('77076d0a7318a57d3c16c17251b26645df4c2f87ebc0992ab177fba51db92c2a'))),
    '8520f0098930a754748b7ddcb43ef75a0dbf3a0d26381af4eba4a98eaa9b4e6a',
);

// Same vector as the Rust test `web_seal::tests::javascript_vector`.
const server = x25519Base(new Uint8Array(32).fill(7));
assert.equal(hex(server), '13be4feaeaf204c7fd3358fc9c00721881d174278128227ec674f37f7fe97b6d');
const sealed = sealWith(new Uint8Array(32).fill(9), new Uint8Array(16).fill(1), server, utf8('veldra'));
assert.deepEqual(sealed, {
    key: '57db4b359f23ae5e146e4e2512056704722506348c150c14753d0c933d04d421',
    nonce: '01010101010101010101010101010101',
    data: '61945bc84ebd',
    tag: 'b8591330a5df2fab1501425ceb93e224250f183e386c36cce7482b31f7273847',
});
console.log('web seal: ok');
