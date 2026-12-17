/**
 * "Moderation log" page (#238): everything the network masked or folded,
 * how many people wanted it and why. Every Veldra redoes the same count
 * with the signed votes it received (`GET /v1/moderation`): nobody can mask
 * anything in secret. Lines: listings masked or restored by vote, forum
 * posts folded by the community, authors lowered by the automatic anti-spam.
 */
import { api } from './api.js';
import { locale, t } from './i18n.js';
import { el, icon } from './ui.js';
import { trustChip } from './trust.js';

const FILTERS = ['all', 'masked', 'folded', 'auto', 'restored'];
const PERIODS = [7, 30, 90];

const nf = (n, digits = 0) => Number(n ?? 0).toLocaleString(locale(), { maximumFractionDigits: digits });

function when(at) {
    const secs = Math.max(0, Date.now() / 1000 - at);
    if (secs < 3600) return t('jr.minutesAgo', { n: Math.max(1, Math.round(secs / 60)) });
    if (secs < 86_400) return t('jr.hoursAgo', { n: Math.round(secs / 3600) });
    return new Date(at * 1000).toLocaleString(locale(), { day: 'numeric', month: 'short', hour: '2-digit', minute: '2-digit' });
}

/** All lines, newest first, each with its kind. */
function lines(data) {
    const out = [];
    for (const l of data.listings ?? []) out.push({ kind: l.event === 'restored' ? 'restored' : 'masked', at: l.at, l });
    for (const p of data.forum?.folded ?? []) out.push({ kind: 'folded', at: p.at, p });
    for (const a of data.forum?.lowered ?? []) out.push({ kind: 'auto', at: a.at, a });
    return out.sort((x, y) => y.at - x.at);
}

function voicesBox(id) {
    const box = el('div', { class: 'jr-voices', hidden: true });
    let loaded = false;
    const toggle = async (button) => {
        box.hidden = !box.hidden;
        button.setAttribute('aria-expanded', String(!box.hidden));
        if (loaded || box.hidden) return;
        loaded = true;
        box.replaceChildren(el('p', { class: 'muted', text: t('jr.loading') }));
        try {
            const { voices } = await api.moderationVoices(id);
            box.replaceChildren(
                el('p', { class: 'jr-voices__head', text: t('jr.voicesHead') }),
                ...voices.map((v) => el('div', { class: `jr-voice${v.reason === 'keep' ? ' jr-voice--keep' : ''}` },
                    el('strong', { text: v.mine ? t('jr.you') : (v.name || v.key) }),
                    trustChip(v.rank, { short: true }) ?? el('span'),
                    el('small', { text: v.reason === 'keep' ? t('jr.keepVoice') : t(`rem.reason.${v.reason}`) }),
                    el('span', { class: 'jr-voice__w', text: nf(v.weight, 2) }))),
                ...(voices.length ? [] : [el('p', { class: 'muted', text: t('jr.noVoices') })]));
        } catch {
            box.replaceChildren(el('p', { class: 'muted', text: t('jr.voicesUnavailable') }));
        }
    };
    return { box, toggle };
}

function listingLine(l) {
    const restored = l.event === 'restored';
    const { box, toggle } = voicesBox(l.id);
    const open = () => document.dispatchEvent(new CustomEvent('fiche:open', { detail: l.id }));
    return el('li', { class: 'jr-item' },
        el('span', { class: `jr-ic jr-ic--${restored ? 'back' : 'hide'}` }, icon(restored ? 'refresh' : l.reason === 'malware' ? 'alert' : 'trash')),
        el('div', { class: 'jr-body' },
            el('p', { class: 'jr-title' }, el('span', { text: l.title }), el('span', { class: 'jr-kind', text: t('jr.kindListing') }),
                restored && el('span', { class: 'jr-badge jr-badge--ok', text: t('jr.restoredBadge') }),
                !restored && !l.removed && el('span', { class: 'jr-badge', text: t('jr.backSince') })),
            el('div', { class: 'jr-meta' },
                el('span', {}, t('jr.sharedBy'), ' ', el('b', { text: l.publisher_name || '—' })),
                trustChip(l.publisher_rank, { short: true }),
                el('span', {}, icon('users', 'icon--sm'), el('span', { text: t('jr.voices', { n: l.voters, weight: nf(l.weight, 2) }) })),
                l.trusted > 0 && el('span', {}, icon('shield', 'icon--sm'), el('span', { text: t('jr.trusted', { n: l.trusted }) })),
                l.keepers > 0 && el('span', { class: 'jr-keep' }, icon('check-circle', 'icon--sm'), el('span', { text: t('jr.keepers', { n: l.keepers }) }))),
            el('p', { class: 'jr-why' }, restored
                ? t('jr.restoredWhy')
                : el('b', { text: t('jr.maskedWhy', { reason: l.reason ? t(`rem.reason.${l.reason}`) : '—' }) }))),
        el('div', { class: 'jr-acts' },
            el('time', { datetime: new Date(l.at * 1000).toISOString(), text: when(l.at) }),
            el('button', { class: 'btn btn--ghost btn--sm', type: 'button', onclick: open, text: t(l.removed ? 'jr.openAnyway' : 'jr.open') }),
            el('button', { class: 'btn btn--ghost btn--sm', type: 'button', 'aria-expanded': 'false', onclick: (e) => toggle(e.currentTarget), text: t('jr.seeVoices') })),
        box);
}

function foldedLine(p) {
    return el('li', { class: 'jr-item' },
        el('span', { class: 'jr-ic jr-ic--fold' }, icon('chat')),
        el('div', { class: 'jr-body' },
            el('p', { class: 'jr-title' }, el('span', { text: `« ${p.title} »` }),
                el('span', { class: 'jr-kind', text: p.category ? t('jr.kindForumIn', { category: t(`forum.cat.${p.category}`) }) : t('jr.kindForum') })),
            el('div', { class: 'jr-meta' },
                el('span', {}, t('jr.writtenBy'), ' ', el('b', { text: p.pseudo || '—' })),
                trustChip(p.level, { short: true }),
                el('span', {}, icon('users', 'icon--sm'), el('span', { text: t('jr.voices', { n: p.people, weight: nf(p.weight, 2) }) }))),
            el('p', { class: 'jr-why' }, el('b', { text: t('jr.foldedWhy', { reason: p.reason ? t(`forum.reason.${p.reason}`) : '—' }) }), ' ', t('jr.foldedStill'))),
        el('div', { class: 'jr-acts' },
            el('time', { text: when(p.at) }),
            el('a', { class: 'btn btn--ghost btn--sm', href: '#forum', text: t('jr.toForum') })));
}

function autoLine(a) {
    const flags = ['junk', 'burst', 'masked_topics', 'blocked'].filter((f) => a.penalty?.[f]);
    return el('li', { class: 'jr-item' },
        el('span', { class: 'jr-ic jr-ic--auto' }, icon('gauge')),
        el('div', { class: 'jr-body' },
            el('p', { class: 'jr-title' }, el('span', { text: t('jr.lowered', { pseudo: a.pseudo || '—', level: t(`trust.level.${a.level}`) }) }),
                el('span', { class: 'jr-kind', text: t('jr.kindAuto') })),
            el('div', { class: 'jr-meta' },
                el('span', { text: t('jr.posts', { n: a.posts }) }),
                ...flags.map((f) => el('span', { text: t(`jr.flag.${f}`) }))),
            el('p', { class: 'jr-why', text: t('jr.autoWhy') })),
        el('div', { class: 'jr-acts' }, el('time', { text: when(a.at) })));
}

/** A text cell a spreadsheet would read as a formula gets a leading quote. */
export function csvCell(v) {
    let text = String(v ?? '');
    if (typeof v !== 'number' && /^[=+\-@\t\r]/.test(text)) text = `'${text}`;
    return `"${text.replaceAll('"', '""')}"`;
}

function csv(all) {
    const q = csvCell;
    const rows = [['date', 'kind', 'title', 'author', 'reason', 'voters', 'weight', 'keep'].join(',')];
    for (const x of all) {
        const date = new Date(x.at * 1000).toISOString();
        if (x.l) rows.push([date, x.kind, x.l.title, x.l.publisher_name, x.l.reason, x.l.voters, x.l.weight, x.l.keepers].map(q).join(','));
        if (x.p) rows.push([date, x.kind, x.p.title, x.p.pseudo, x.p.reason, x.p.people, x.p.weight, ''].map(q).join(','));
        if (x.a) rows.push([date, x.kind, '', x.a.pseudo, x.a.level, '', '', ''].map(q).join(','));
    }
    const url = URL.createObjectURL(new Blob([`${rows.join('\n')}\n`], { type: 'text/csv' }));
    el('a', { href: url, download: 'veldra-moderation.csv' }).click();
    setTimeout(() => URL.revokeObjectURL(url), 10_000);
}

export function initJournal() {
    const view = document.querySelector('[data-view="journal"]');
    if (!view) return;
    const list = view.querySelector('[data-jr-list]');
    const chips = view.querySelector('[data-jr-filters]');
    const side = view.querySelector('[data-jr-side]');
    const period = view.querySelector('[data-jr-period]');
    const exportButton = view.querySelector('[data-jr-export]');
    let filter = 'all';
    let all = [];
    let data = null;

    period.replaceChildren(...PERIODS.map((d) => new Option(t('jr.lastDays', { n: d }), String(d), false, d === 30)));

    function show() {
        const counts = Object.fromEntries(FILTERS.map((f) => [f, f === 'all' ? all.length : all.filter((x) => x.kind === f).length]));
        chips.replaceChildren(...FILTERS.map((f) => el('button', {
            class: 'chip', type: 'button', 'aria-pressed': String(f === filter),
            onclick: () => { filter = f; show(); },
        }, el('span', { text: t(`jr.filter.${f}`) }), el('span', { class: 'chip__count', text: nf(counts[f]) }))));
        const shown = all.filter((x) => filter === 'all' || x.kind === filter);
        list.replaceChildren(...shown.map((x) => (x.l ? listingLine(x.l) : x.p ? foldedLine(x.p) : autoLine(x.a))));
        if (!shown.length) list.append(el('li', { class: 'jr-empty' }, icon('check-circle'), el('span', { text: t('jr.empty') })));
        const masked = counts.masked;
        side.replaceChildren(
            el('div', { class: 'card jr-card' },
                el('h2', {}, icon('calendar', 'icon--sm'), el('span', { text: t('jr.periodTitle', { n: data.days }) })),
                el('div', { class: 'jr-stats' },
                    el('div', {}, el('span', { text: t('jr.filter.masked') }), el('b', { text: nf(masked) })),
                    el('div', {}, el('span', { text: t('jr.filter.restored') }), el('b', { text: nf(counts.restored) })),
                    el('div', {}, el('span', { text: t('jr.filter.folded') }), el('b', { text: nf(counts.folded) })),
                    el('div', {}, el('span', { text: t('jr.share', { n: nf(data.catalogue_total) }) }),
                        el('b', { text: `${nf(data.catalogue_total ? (masked / data.catalogue_total) * 100 : 0, 2)} %` })))),
            el('div', { class: 'card jr-card' },
                el('h2', {}, icon('shield', 'icon--sm'), el('span', { text: t('jr.rulesTitle') })),
                el('ul', { class: 'jr-rules' },
                    ['users', 'block', 'search', 'check-circle'].map((ic, i) => el('li', {}, icon(ic, 'icon--sm'), el('span', { text: t(`jr.rule${i + 1}`) }))))),
            el('div', { class: 'card jr-card' },
                el('h2', {}, icon('info', 'icon--sm'), el('span', { text: t('jr.whereTitle') })),
                el('p', { text: t('jr.whereText') })));
    }

    async function load() {
        try {
            data = await api.moderationLog(Number(period.value) || 30);
            all = lines(data);
            show();
        } catch {
            list.replaceChildren(el('li', { class: 'jr-empty' }, icon('alert'), el('span', { text: t('jr.unavailable') })));
        }
    }

    period.addEventListener('change', load);
    exportButton.addEventListener('click', () => csv(all.filter((x) => filter === 'all' || x.kind === filter)));
    document.addEventListener('view:show', (event) => { if (event.detail === 'journal') load(); });
}
