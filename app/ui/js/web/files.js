/**
 * Files on the server's web page, which has no system file picker:
 *  - folders: a small explorer of the SERVER's folders (what the app's
 *    "Choose a folder…" gives on a PC);
 *  - files sent from the browser (.torrent, backup): read here, sent to the
 *    server;
 *  - files received (backup, .torrent, text): saved by the browser.
 */
import { t } from '../i18n.js';
import { el, errorMessage, formatBytes, icon } from '../ui.js';

/** Bytes → base 64. */
export function toBase64(bytes) {
    let binary = '';
    for (let i = 0; i < bytes.length; i += 0x8000) {
        binary += String.fromCharCode(...bytes.subarray(i, i + 0x8000));
    }
    return btoa(binary);
}

/** Lets the browser save a file (`data`: base 64, or text with `text`). */
export function saveFile(name, data, { text = false, type = 'application/octet-stream' } = {}) {
    const blob = text
        ? new Blob([data], { type: 'text/plain;charset=utf-8' })
        : new Blob([Uint8Array.from(atob(data), (c) => c.charCodeAt(0))], { type });
    const url = URL.createObjectURL(blob);
    const link = el('a', { href: url, download: name, hidden: true });
    document.body.append(link);
    link.click();
    link.remove();
    setTimeout(() => URL.revokeObjectURL(url), 10_000);
    return name;
}

/** Opens the browser's file picker; resolves to the chosen files (empty if cancelled). */
export function chooseFiles({ accept = '', multiple = false } = {}) {
    return new Promise((resolve) => {
        const input = el('input', { type: 'file', accept, hidden: true });
        input.multiple = multiple;
        let done = false;
        const finish = (files) => {
            if (done) return;
            done = true;
            input.remove();
            resolve(files);
        };
        input.addEventListener('change', () => finish([...(input.files ?? [])]));
        input.addEventListener('cancel', () => finish([]));
        document.body.append(input);
        input.click();
    });
}

/** Reads a chosen file: `{ name, data }` (base 64). */
export async function readFile(file) {
    return { name: file.name, data: toBase64(new Uint8Array(await file.arrayBuffer())) };
}

/**
 * Explorer of the server's folders. `list(path, files)` asks the server for
 * the subfolders (`{ path, parent, folders, files }`, starting points when
 * `path` is null). Modes: `folder` resolves to the chosen folder, `file` to
 * the chosen file, `view` only shows a folder (the app's "Open the folder").
 * `start`: the folder shown first. Resolves to the chosen path, or null.
 */
export function pickServerFolder(list, { mode = 'folder', start = null } = {}) {
    return new Promise((resolve) => {
        const crumbs = el('code', { class: 'code break web-folders__path' });
        const items = el('ul', { class: 'web-folders__list', role: 'listbox' });
        const status = el('p', { class: 'muted', role: 'status' });
        const up = el('button', { class: 'btn btn--ghost btn--sm', type: 'button' }, icon('chevron', 'icon--sm web-folders__up'), el('span', { text: t('web.folders.up') }));
        const withFiles = mode !== 'folder';
        const title = t(mode === 'file' ? 'web.files.title' : mode === 'view' ? 'web.files.viewTitle' : 'web.folders.title');
        const choose = el('button', { class: 'btn btn--primary', type: 'button', text: t('web.folders.choose'), hidden: mode !== 'folder' });
        const cancel = el('button', { class: 'btn btn--ghost', type: 'button', text: t(mode === 'view' ? 'common.close' : 'common.cancel') });
        const dialog = el('dialog', { class: 'modal web-folders', 'aria-label': title },
            el('div', { class: 'modal__head' },
                el('h2', { class: 'modal__title', text: title })),
            el('div', { class: 'modal__body' },
                el('p', { class: 'muted', text: t('web.folders.lead') }),
                el('div', { class: 'row' }, up, crumbs),
                items, status),
            el('div', { class: 'modal__foot' }, cancel, choose));
        let current = null;
        let parent = null;

        async function open(path, fallback = false) {
            status.textContent = t('web.folders.loading');
            try {
                const reply = await list(path, withFiles);
                current = reply.path;
                parent = reply.parent;
                crumbs.textContent = current ?? t('web.folders.roots');
                up.disabled = !current;
                choose.disabled = !current;
                const join = (name) => (current ? `${current.replace(/\/$/, '')}/${name}` : name);
                const files = reply.files ?? [];
                items.replaceChildren(
                    ...reply.folders.map((name) => {
                        const b = el('button', { class: 'web-folders__item', type: 'button' }, icon('folder', 'icon--sm'), el('span', { text: name }));
                        b.addEventListener('click', () => open(join(name)));
                        return el('li', {}, b);
                    }),
                    ...files.map((f) => {
                        const size = el('span', { class: 'muted web-folders__size', text: formatBytes(f.size) });
                        const b = el('button', { class: 'web-folders__item', type: 'button', disabled: mode !== 'file' }, icon('cat-document', 'icon--sm'), el('span', { text: f.name }), size);
                        b.addEventListener('click', () => close(join(f.name)));
                        return el('li', {}, b);
                    }));
                const count = reply.folders.length + files.length;
                status.textContent = count ? (reply.more ? t('web.folders.more') : '') : t(withFiles ? 'web.files.empty' : 'web.folders.empty');
            } catch (err) {
                // A start folder that does not exist (any more): the starting points.
                if (fallback) return open(null);
                status.textContent = errorMessage(err);
            }
            return undefined;
        }

        const close = (value) => {
            dialog.close();
            dialog.remove();
            resolve(value);
        };
        up.addEventListener('click', () => open(parent));
        choose.addEventListener('click', () => close(current));
        cancel.addEventListener('click', () => close(null));
        dialog.addEventListener('cancel', (e) => { e.preventDefault(); close(null); });
        document.body.append(dialog);
        dialog.showModal();
        open(start, Boolean(start));
    });
}
