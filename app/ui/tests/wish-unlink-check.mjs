// Checks how "I have it" is undone on the shares (Catalogue › Requests).
// Run: node app/ui/tests/wish-unlink-check.mjs
import assert from 'node:assert/strict';
import { fileURLToPath } from 'node:url';
import { dirname, join } from 'node:path';

const ui = join(dirname(fileURLToPath(import.meta.url)), '..');
const { unlinkShares } = await import(join(ui, 'js/wish-unlink.js'));

const share = (path, extra = {}) => ({ path, category: 'film', title: '', description: '', pseudo: '', library: false, tmdb: '', ...extra });
const work = 'movie:603';

// A simple share keeps its settings and only loses the work.
assert.deepEqual(
    unlinkShares([share('/films/Matrix', { title: 'Matrix', tmdb: work })], work),
    [share('/films/Matrix', { title: 'Matrix' })],
);

// Shares linked to another work are left alone.
const other = share('/films/Dune', { tmdb: 'movie:438631' });
assert.deepEqual(unlinkShares([other], work), [other]);

// A library item made a separate share by "I have it" goes back to its library.
const lib = share('/films', { library: true });
assert.deepEqual(unlinkShares([lib, share('/films/Matrix', { tmdb: work })], work), [lib]);
assert.deepEqual(unlinkShares([lib, share('/films/Matrix/', { tmdb: work })], work), [lib]);

// Windows paths too.
const winLib = share('D:\\Films', { library: true });
assert.deepEqual(unlinkShares([winLib, share('D:\\Films\\Matrix', { tmdb: work })], work), [winLib]);

// An item deeper than the library's own items stays a share, without the work.
assert.deepEqual(
    unlinkShares([lib, share('/films/SF/Matrix', { tmdb: work })], work),
    [lib, share('/films/SF/Matrix')],
);

// Library with items chosen by hand: only one of them goes back.
const picked = share('/films', { library: true, items: [{ name: 'SF/Matrix', category: 'film' }] });
assert.deepEqual(unlinkShares([picked, share('/films/SF/Matrix', { tmdb: work })], work), [picked]);
assert.deepEqual(
    unlinkShares([picked, share('/films/Dune', { tmdb: work })], work),
    [picked, share('/films/Dune')],
);

// A share with its own title, description or .torrent is kept.
assert.deepEqual(
    unlinkShares([lib, share('/films/Matrix', { title: 'Matrix', tmdb: work })], work),
    [lib, share('/films/Matrix', { title: 'Matrix' })],
);
assert.deepEqual(
    unlinkShares([lib, share('/films/Matrix', { torrent: '/t/m.torrent', tmdb: work })], work),
    [lib, share('/films/Matrix', { torrent: '/t/m.torrent' })],
);

// A folder next to the library, with a similar name, is not one of its items.
assert.deepEqual(
    unlinkShares([lib, share('/films-hd/Matrix', { tmdb: work })], work),
    [lib, share('/films-hd/Matrix')],
);

console.log('OK: undoing "I have it"');
