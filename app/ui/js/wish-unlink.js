/**
 * Requests › undoing "I have it" (mistaken film): which shares lose the
 * work. Kept apart from wishes.js so that it can be tested without a page.
 */

/** `path` relative to `parent` ("/" separators), or null if outside it. */
function relativeTo(path, parent) {
    const norm = (p) => String(p).replace(/\\/g, '/').replace(/\/+$/, '');
    const [child, base] = [norm(path), norm(parent)];
    return child.startsWith(`${base}/`) ? child.slice(base.length + 1) : null;
}

/**
 * Shares once "I have it" is undone for `work`: the linked ones lose the
 * work. A bare share (no title, description nor .torrent of its own) that
 * is an item of a shared library is removed, so the item goes back to the
 * library, as before "I have it".
 */
export function unlinkShares(shares, work) {
    const libraries = shares.filter((s) => s.library);
    const backToLibrary = (s) => libraries.some((lib) => {
        const rel = relativeTo(s.path, lib.path);
        if (rel === null) return false;
        // Library with items chosen by hand: only one of them.
        const items = lib.items ?? [];
        return items.length ? items.some((i) => i.name === rel) : !rel.includes('/');
    });
    return shares.flatMap((s) => {
        if (s.library || s.tmdb !== work) return [s];
        if (!s.title && !s.description && !s.torrent && backToLibrary(s)) return [];
        return [{ ...s, tmdb: '' }];
    });
}
