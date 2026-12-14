/**
 * "Trust" of a sharer (#29): their level, read only from the reviews left on
 * their listings. Nobody rates a person. Shown as a shield chip with a
 * five-notch gauge on cards, listings, the chat, and in the sharer's profile,
 * which explains where the level comes from. Names and titles come from the
 * network: everything goes through `el()`.
 */
import { api } from './api.js';
import { locale, t } from './i18n.js';
import { bindDialog, el, errorMessage, formatDate, icon, toast } from './ui.js';
import { bareChip } from './bare.js';

/** Levels sent by the service, with their colour and their notches. */
const LEVELS = {
    tres_fiable: { tone: 'top', notches: 5 },
    fiable: { tone: 'ok', notches: 4 },
    neutre: { tone: 'mid', notches: 3 },
    nouveau: { tone: 'new', notches: 0 },
    douteux: { tone: 'warn', notches: 2 },
    pieges: { tone: 'bad', notches: 1 },
};
const ORDER = ['tres_fiable', 'fiable', 'neutre', 'nouveau', 'douteux', 'pieges'];

export const isLevel = (rank) => Boolean(LEVELS[rank]);

const nf = (n) => Number(n ?? 0).toLocaleString(locale());
const avg = (n) => Number(n).toLocaleString(locale(), { minimumFractionDigits: 1, maximumFractionDigits: 1 });

/**
 * Shield chip: level and gauge. `label: false` keeps only the shield and the
 * notches (narrow cards); `short` uses the short wording ("Trap").
 */
export function trustChip(rank, { label = true, short = false, size = '' } = {}) {
    const level = LEVELS[rank];
    if (!level) return null;
    const bad = rank === 'douteux' || rank === 'pieges';
    const text = short && rank === 'pieges' ? t('trust.short.pieges') : t(`trust.level.${rank}`);
    const notches = el('span', { class: 'trust__notches', 'aria-hidden': 'true' },
        [1, 2, 3, 4, 5].map((i) => el('i', { class: i <= level.notches ? 'on' : null })));
    return el('span', {
        class: ['trust', `trust--${level.tone}`, size && `trust--${size}`, !label && 'trust--bare'].filter(Boolean).join(' '),
        title: t('trust.chipTitle', { level: t(`trust.level.${rank}`), help: t(`trust.help.${rank}`) }),
        'aria-label': `${t('trust.name')} : ${t(`trust.level.${rank}`)}`,
    }, icon(bad ? 'alert' : 'shield', 'icon--sm'), label && el('span', { text }), notches);
}

// Levels already asked, for the chat and the people online (one minute).
const cache = new Map();
const CACHE_MS = 60_000;

/** Levels of several sharers: { key: { rank, score, reviewers } }. */
export async function levelsOf(keys) {
    const now = Date.now();
    const wanted = [...new Set(keys.filter(Boolean).map((k) => k.toLowerCase()))];
    const missing = wanted.filter((k) => !(cache.get(k)?.at > now - CACHE_MS));
    if (missing.length) {
        try {
            const found = await api.publishersReputation(missing);
            for (const k of missing) cache.set(k, { at: now, rep: found?.[k] ?? null });
        } catch {
            /* service busy: no chip this time */
        }
    }
    return Object.fromEntries(wanted.map((k) => [k, cache.get(k)?.rep]).filter(([, r]) => r));
}

let profileDialog;
let helpDialog;

function dialog(existing, wide = true) {
    if (existing) return existing;
    const title = el('h2', { class: 'modal__title' });
    const body = el('div', { class: 'modal__body' });
    const node = el('dialog', { class: `modal${wide ? ' modal--wide' : ''} trust-dialog` },
        el('div', { class: 'modal__head' }, title,
            el('button', { class: 'icon-btn', type: 'button', 'data-close': '', title: t('common.close'), 'aria-label': t('common.close') }, icon('close'))),
        body);
    document.body.append(node);
    bindDialog(node);
    node.parts = { title, body };
    return node;
}

/** Explains how the level is computed, with the scale of levels. */
export function openTrustHelp() {
    helpDialog = dialog(helpDialog);
    const { title, body } = helpDialog.parts;
    title.textContent = t('trust.help.title');
    const step = (n) => el('div', { class: 'trust-step' },
        el('span', { class: 'trust-step__n', text: String(n) }),
        el('strong', { text: t(`trust.help.s${n}`) }),
        el('p', { text: t(`trust.help.s${n}.text`) }));
    body.replaceChildren(
        el('p', { class: 'muted', text: t('trust.help.lead') }),
        el('div', { class: 'trust-steps' }, [1, 2, 3, 4].map(step)),
        el('section', { class: 'trust-box' },
            el('h4', { class: 'trust-box__title', text: t('trust.help.levels') }),
            el('div', { class: 'trust-scale' }, ORDER.map((rank) => el('div', { class: 'trust-scale__row' },
                el('span', {}, trustChip(rank)), el('span', { text: t(`trust.help.${rank}`) }))))),
        el('p', { class: 'trust-note' }, icon('info', 'icon--sm'), el('span', { text: t('trust.help.note') })));
    if (!helpDialog.open) helpDialog.showModal();
}

function stars(average) {
    const n = Math.max(0, Math.min(5, Math.round(average)));
    return '★'.repeat(n) + '☆'.repeat(5 - n);
}

function breakdownBox(p) {
    const rows = p.breakdown.map((k) => {
        const fill = el('i');
        // Width through the CSSOM: the CSP refuses style attributes.
        fill.style.width = `${Math.round(k.share * 100)}%`;
        return el('div', { class: 'trust-kind' },
            el('span', { class: 'trust-kind__who' },
                el('strong', { text: t(`trust.kind.${k.kind}`) }),
                el('small', { text: k.capped ? `${t(`trust.kind.${k.kind}.help`)} · ${t('trust.kind.capped')}` : t(`trust.kind.${k.kind}.help`) })),
            el('span', { class: 'muted', text: t('trust.voices', { n: nf(k.voices) }) }),
            el('span', { class: 'trust-stars', text: `★ ${avg(k.average)}` }),
            el('span', { class: 'trust-kind__weight', title: t('trust.share', { n: Math.round(k.share * 100) }) }, fill));
    });
    return el('section', { class: 'trust-box' },
        el('h4', { class: 'trust-box__title', text: t('trust.whereFrom') }),
        rows.length ? rows : el('p', { class: 'muted', text: t('trust.noVoices') }),
        rows.length > 0 && el('p', { class: 'trust-note' }, icon('info', 'icon--sm'), el('span', { text: t('trust.oneVoice') })));
}

function listingsBox(p, onOpen) {
    const line = (r) => el('li', {},
        el('button', { class: 'link trust-listing', type: 'button', onclick: () => onOpen(r.id) },
            el('span', { text: r.variant ? `${r.title} · ${r.variant}` : r.title })),
        el('span', { class: 'trust-stars' }, stars(r.average), el('small', { class: 'muted', text: ` ${nf(r.count)}` })));
    const best = p.best.map(line);
    const worst = p.worst.map(line);
    if (best.length && worst.length) worst[0].classList.add('trust-list__split');
    return el('section', { class: 'trust-box' },
        el('h4', { class: 'trust-box__title', text: t('trust.bestWorst') }),
        best.length + worst.length
            ? el('ul', { class: 'trust-list' }, best, worst)
            : el('p', { class: 'muted', text: t('trust.noRated') }));
}

const PAGE = 20;

/** Every listing of the sharer, most recent first, by pages. */
function allListingsBox(p, onOpen) {
    const list = el('ul', { class: 'trust-all' });
    const more = el('button', { class: 'btn btn--ghost btn--sm', type: 'button', text: t('profile.more') });
    let offset = 0;
    const add = (items) => {
        list.append(...items.map((r) => el('li', {},
            el('button', { class: 'trust-all__row', type: 'button', onclick: () => onOpen(r.id) },
                el('span', { class: 'trust-all__title', text: r.variant ? `${r.title} · ${r.variant}` : r.title }),
                el('span', { class: 'trust-all__meta' },
                    r.bare && bareChip(true),
                    r.count > 0 && el('span', { class: 'trust-stars', text: `★ ${avg(r.average)} (${nf(r.count)})` }),
                    el('span', { class: 'muted', text: `${t(`category.${r.category}`)} · ${formatDate(r.published_at)}` }))))));
        offset += items.length;
        more.hidden = offset >= p.listings || (offset > PAGE && items.length < PAGE);
    };
    more.onclick = async () => {
        more.disabled = true;
        try {
            add(await api.publisherListings(p.publisher, offset, PAGE));
        } catch (err) {
            toast(errorMessage(err), 'error');
        }
        more.disabled = false;
    };
    add(p.recent ?? []);
    return el('section', { class: 'trust-box' },
        el('h4', { class: 'trust-box__title', text: t('profile.listings', { n: nf(p.listings) }) }),
        offset ? list : el('p', { class: 'muted', text: t('profile.noListings') }),
        more);
}

/** Reviews left on the sharer's listings: each one opens its listing. */
function receivedBox(p, onOpen) {
    const items = p.received ?? [];
    return el('section', { class: 'trust-box' },
        el('h4', { class: 'trust-box__title', text: t('profile.received', { n: nf(p.reviews) }) }),
        items.length
            ? el('ul', { class: 'trust-reviews' }, items.map((r) => el('li', {},
                el('button', { class: 'trust-review', type: 'button', onclick: () => onOpen(r.listing), title: t('profile.openListing') },
                    el('span', { class: 'trust-review__head' },
                        el('span', { class: 'trust-stars', text: stars(r.rating) }),
                        el('strong', { text: r.author_name }),
                        el('span', { class: 'muted', text: formatDate(r.written_at) })),
                    r.text && el('span', { class: 'trust-review__text', text: r.text }),
                    el('span', { class: 'trust-review__on', text: `${t('profile.on')} ${r.title} ›` })))))
            : el('p', { class: 'muted', text: t('trust.noRated') }));
}

/** Profile of a sharer: their level and where it comes from. */
export async function openPublisherProfile(publisher, name = '') {
    if (!publisher) return;
    profileDialog = dialog(profileDialog);
    const { title, body } = profileDialog.parts;
    title.textContent = t('trust.profileTitle');
    body.replaceChildren(el('p', { class: 'muted', text: t('rev.loading') }));
    if (!profileDialog.open) profileDialog.showModal();
    let p;
    try {
        p = await api.publisherProfile(publisher);
    } catch (err) {
        body.replaceChildren(el('p', { class: 'muted', text: `${t('trust.unavailable')} ${errorMessage(err)}` }));
        return;
    }
    const who = p.name || name || p.fingerprint;
    const open = (id) => {
        profileDialog.close();
        document.dispatchEvent(new CustomEvent('fiche:open', { detail: id }));
    };
    const stat = (value, label, cls = '') => el('div', { class: 'trust-stat' },
        el('strong', { class: cls, text: value }), el('span', { text: label }));
    body.replaceChildren(
        el('div', { class: 'trust-hero' },
            el('span', { class: 'trust-hero__avatar', text: who.slice(0, 1).toUpperCase() }),
            el('div', {},
                el('h3', { class: 'trust-hero__name', text: who }),
                el('span', { class: 'trust-hero__fp', text: p.since ? `${p.fingerprint} · ${t('trust.since', { date: formatDate(p.since) })}` : p.fingerprint })),
            el('div', { class: 'trust-hero__level' },
                p.me ? el('span', { class: 'muted', text: t('trust.mine') }) : trustChip(p.reputation.rank, { size: 'lg' }),
                !p.me && el('span', { class: 'muted trust-hero__here', text: t('trust.computedHere') }))),
        el('div', { class: 'trust-stats' },
            stat(nf(p.listings), t('trust.stat.listings')),
            stat(nf(p.rated_listings), t('trust.stat.rated')),
            stat(nf(p.reviews), t('trust.stat.reviews', { n: nf(p.reputation.reviewers) })),
            stat(p.average ? `★ ${avg(p.average)}` : '—', t('trust.stat.average'), 'trust-stars')),
        p.bare?.warn ? el('p', { class: 'bare-warning__head bare-warning' }, icon('alert', 'icon--sm'),
            el('span', {}, el('strong', { text: t('bare.warnTitle') }), ' ',
                t('bare.warnText', { bare: nf(p.bare.bare), listings: nf(p.bare.listings) }))) : null,
        el('div', { class: 'trust-cols' }, breakdownBox(p), listingsBox(p, open)),
        el('div', { class: 'trust-cols' }, allListingsBox(p, open), receivedBox(p, open)),
        el('p', { class: 'trust-note' }, icon('info', 'icon--sm'),
            el('span', { text: `${t('trust.notDirect', { name: who })} ` }),
            el('button', { class: 'link', type: 'button', text: `${t('trust.how')} ›`, onclick: openTrustHelp })));
}
