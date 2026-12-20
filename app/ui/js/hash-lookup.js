/**
 * Search by fingerprint (#235): a magnet link or a torrent fingerprint
 * pasted in the search bar opens a card right under it, with what decides
 * whether to download: sources, reviews, the sharer's Trust, the files
 * check and the removal votes. A listing masked by vote is still shown for
 * its exact fingerprint, behind a warning. Titles and names come from the
 * network: everything goes through `el()`.
 */
import { api } from './api.js';
import { locale, t } from './i18n.js';
import { downloadButton } from './destination.js';
import { ratingBadge } from './listing-reviews.js';
import { trustChip } from './trust.js';
import { el, errorMessage, formatBytes, icon, toast } from './ui.js';

const BASE32 = 'abcdefghijklmnopqrstuvwxyz234567';

/** Base 32 fingerprint (32 characters, old magnet links) to base 16. */
function base32ToHex(text) {
    let bits = '';
    for (const c of text.toLowerCase()) {
        const v = BASE32.indexOf(c);
        if (v < 0) return null;
        bits += v.toString(2).padStart(5, '0');
    }
    return bits.match(/.{4}/g).map((b) => parseInt(b, 2).toString(16)).join('');
}

/**
 * Fingerprint (40 lowercase hex characters) carried by a search: a magnet
 * link (hex or base 32) or a bare fingerprint. Anything else: null.
 */
export function pastedHash(text) {
    const value = String(text ?? '').trim();
    const magnet = /^magnet:\?.*?xt=urn:btih:([0-9a-z]+)/i.exec(value);
    const raw = magnet ? magnet[1] : value;
    if (/^[0-9a-f]{40}$/i.test(raw)) return raw.toLowerCase();
    if (/^[a-z2-7]{32}$/i.test(raw) && (magnet || /\d/.test(raw))) return base32ToHex(raw);
    return null;
}

const short = (hash) => `${hash.slice(0, 8)}…${hash.slice(-8)}`;
const nf = (n) => Number(n ?? 0).toLocaleString(locale());

function check(tone, iconName, title, text) {
    return el('div', { class: `hl-check hl-check--${tone}` }, icon(iconName, 'icon--sm'),
        el('div', {}, el('strong', { text: title }), el('small', { text })));
}

function sourcesCheck(f) {
    const h = f.health;
    if (!h || (!h.checked_at && !h.alive_at)) return check('muted', 'users', t('hash.sourcesUnknown'), t('hash.sourcesUnknownHelp'));
    if (h.peers > 0) return check('ok', 'users', t('hash.sources', { n: nf(h.peers) }), h.by_peer ? t('hash.sourcesByPeer') : t('hash.sourcesHere'));
    return check('warn', 'users', t('hash.noSource'), t('hash.noSourceHelp'));
}

function trustCheck(f) {
    const rank = f.reputation?.rank;
    if (!rank) return check('ok', 'user', t('hash.yours'), t('hash.yoursHelp'));
    const bad = rank === 'douteux' || rank === 'pieges';
    return check(bad ? 'bad' : rank === 'nouveau' || rank === 'neutre' ? 'muted' : 'ok', 'shield',
        t(`trust.level.${rank}`), t('hash.trustHelp', { n: nf(f.reputation.reviewers) }));
}

function filesCheck(f, done) {
    const program = f.category === 'logiciel' || f.category === 'jeu';
    if (done?.verdict === 'menace') return check('bad', 'block', t('hash.threat'), t('hash.threatHelp'));
    if (done?.verdict === 'verifie') return check('ok', 'shield', t('hash.verified'), t('hash.verifiedHelp'));
    if (program) return check('warn', 'shield', t('hash.programs'), t('hash.programsHelp'));
    return check('ok', 'shield', t('hash.noProgram'), t('hash.noProgramHelp'));
}

function votesCheck(board) {
    if (!board) return check('muted', 'alert', t('hash.votesUnknown'), t('hash.votesUnknownHelp'));
    if (board.removed) return check('bad', 'trash', t('hash.removed', { n: board.voters }), t('hash.removedHelp'));
    if (board.voters) return check('warn', 'alert', t('hash.votes', { n: board.voters, needed: board.needed }), t('hash.votesHelp'));
    return check('ok', 'check-circle', t('hash.noVote'), t('hash.noVoteHelp'));
}

/** Card of a listing found by its fingerprint. */
async function foundCard(hash, id, { onOpen }) {
    const f = await api.catalogueListing(id);
    const [board, downloads, reviews] = await Promise.all([
        api.listingRemoval(id).catch(() => null),
        api.torrents().catch(() => []),
        api.listingReviews(id).catch(() => null),
    ]);
    const done = downloads.find((d) => d.id === hash)?.protection;
    const blocked = done?.verdict === 'menace';
    const removed = Boolean(board?.removed || f.removed);
    const open = el('button', { class: 'btn btn--ghost', type: 'button', 'data-hl-enter': '', onclick: () => onOpen(id) },
        el('span', { text: removed ? t('hash.openAnyway') : t('hash.open') }));
    const download = blocked
        ? el('button', { class: 'btn btn--ghost', type: 'button', disabled: '' }, icon('block', 'icon--sm'), el('span', { text: t('hash.blocked') }))
        : downloadButton(f);
    return [
        removed && el('div', { class: 'hl-alert', role: 'alert' }, icon('alert'),
            el('div', {}, el('strong', { text: t('hash.removedTitle', { n: board?.voters ?? 0 }) }), el('span', { text: t('hash.removedText') }))),
        el('div', { class: 'hl-main' },
            el('div', { class: 'hl-poster', dataset: { category: f.category } }, icon(`cat-${f.category}`)),
            el('div', { class: 'hl-info' },
                el('h3', {}, el('span', { text: f.year ? `${f.title} (${f.year})` : f.title }),
                    f.variant && el('span', { class: 'badge', text: f.variant }),
                    removed && el('span', { class: 'badge hl-badge--bad', text: t('hash.removedBadge') })),
                el('div', { class: 'hl-sub' },
                    el('span', { text: [t(`category.${f.category}`), f.size_bytes ? formatBytes(f.size_bytes) : null].filter(Boolean).join(' · ') }),
                    f.publisher_name && el('span', {}, t('hash.by'), ' ', el('strong', { text: f.publisher_name })),
                    f.reputation?.rank && trustChip(f.reputation.rank),
                    ratingBadge(reviews?.rating)),
                el('div', { class: 'hl-checks' }, sourcesCheck(f), filesCheck(f, done), trustCheck(f), votesCheck(board)),
                el('div', { class: 'hl-actions' }, download, open,
                    el('small', { text: t('hash.enter') })))),
    ];
}

/** Nothing on this PC: download anyway, or ask the other Veldra. */
function missingCard(hash, { onRemote }) {
    const magnet = `magnet:?xt=urn:btih:${hash}`;
    return [el('div', { class: 'hl-empty' },
        icon('search'),
        el('div', {},
            el('strong', { text: t('hash.none') }),
            el('p', { text: t('hash.noneText') }),
            el('div', { class: 'hl-actions' },
                el('button', { class: 'btn btn--primary', type: 'button', 'data-hl-enter': '', onclick: onRemote }, icon('users', 'icon--sm'), el('span', { text: t('hash.seeSearch') })),
                el('button', {
                    class: 'btn btn--ghost', type: 'button',
                    onclick: async (e) => {
                        e.currentTarget.disabled = true;
                        try {
                            await api.torrentAdd(magnet);
                            toast(t('home.magnetAdded'));
                        } catch (err) {
                            toast(errorMessage(err), 'error');
                        }
                    },
                }, icon('download', 'icon--sm'), el('span', { text: t('hash.downloadAnyway') })))))];
}

/**
 * Card under the search bar. `onOpen(id)` opens the listing, `onRemote()`
 * starts the search on the other Veldra.
 */
export function initHashLookup(search, { onOpen, onRemote }) {
    const pop = el('div', { class: 'hl-pop', role: 'dialog', 'aria-label': t('hash.title'), hidden: true });
    const anchor = search.closest('.search') ?? search;
    document.body.append(pop);
    const place = () => {
        const r = anchor.getBoundingClientRect();
        pop.style.left = `${Math.round(r.left)}px`;
        pop.style.top = `${Math.round(r.bottom + 8)}px`;
    };
    window.addEventListener('resize', () => { if (!pop.hidden) place(); });
    let asked = '';

    const close = () => { pop.hidden = true; asked = ''; };
    async function show(hash, magnet) {
        asked = hash;
        const head = (count) => el('div', { class: 'hl-head' }, icon('magnet', 'icon--sm'),
            el('span', {}, t(magnet ? 'hash.recognized' : 'hash.recognizedHash'), ' ', el('code', { text: short(hash) })),
            count && el('strong', { text: count }),
            el('button', { class: 'icon-btn', type: 'button', 'aria-label': t('common.close'), title: t('common.close'), onclick: close }, icon('close')));
        pop.replaceChildren(head(null), el('p', { class: 'hl-wait', text: t('hash.looking') }));
        pop.hidden = false;
        place();
        try {
            const found = await api.catalogueTorrent(hash).catch(() => null);
            if (asked !== hash) return;
            const parts = found?.id
                ? await foundCard(hash, found.id, { onOpen: (id) => { close(); onOpen(id); } })
                : missingCard(hash, { onRemote: () => { close(); onRemote(); } });
            if (asked !== hash) return;
            pop.replaceChildren(head(found?.id ? t('hash.inCatalogue') : null), ...parts.filter(Boolean));
        } catch (err) {
            if (asked === hash) pop.replaceChildren(head(null), el('p', { class: 'hl-wait', text: errorMessage(err) }));
        }
    }

    search.addEventListener('input', () => {
        const hash = pastedHash(search.value);
        if (!hash) close();
        else if (hash !== asked) show(hash, /^magnet:/i.test(search.value.trim()));
    });
    search.addEventListener('keydown', (e) => {
        if (e.key === 'Escape' && !pop.hidden) close();
        if (e.key === 'Enter' && !pop.hidden) pop.querySelector('[data-hl-enter]')?.click();
    });
    document.addEventListener('click', (e) => {
        if (!pop.hidden && !pop.contains(e.target) && !anchor.contains(e.target)) close();
    });
}
