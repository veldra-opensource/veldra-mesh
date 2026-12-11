/**
 * Home dashboard: the default face of Home. One look gives the followed
 * series, the notifications, the sharing goals, the seasons to complete,
 * the duplicates, the requests and a few apps. Every card leads to its full
 * app, which opens on the desktop ("Back to the desktop"); the desktop has a
 * way back here at its top. Which of the two is shown is kept on this PC.
 */
import { api } from './api.js';
import { locale, t } from './i18n.js';
import { el, errorMessage, formatBytes, icon, toast } from './ui.js';
import { cover } from './desktop/covers.js';
import { ago, follow, KIND_ICONS, noticeText } from './desktop/notifications.js';
import { airLabel, daysUntil } from './desktop/series-parts.js';

const POSTERS = 4;
const UPCOMING = 3;
const NOTICES = 4;
const ROWS = 3;
const APPS = 6;
const ACTIVE = ['actif', 'metadonnees', 'attente', 'verification'];
/** Text with a singular form under `key.one` and a plural one under `key.other`. */
const plural = (key, n, vars = {}) => t(`${key}.${n === 1 ? 'one' : 'other'}`, { n, ...vars });
/** Apps the dashboard already shows as a card: left out of the Apps card. */
const AS_CARDS = ['series', 'seasons', 'goals', 'duplicates', 'downloads', 'magnet', 'maker', 'boutique', 'settings', 'customize'];

/**
 * `root`: the dashboard container. `desk`: what it needs from the desktop:
 * `apps()` (available apps: id, icon, title), `open(id)` (opens an app on
 * the desktop) and `show()` (switches to the desktop).
 */
export function createDashboard(root, desk) {
    let pseudo = '';
    let busy = false;

    const card = (name, iconName, title, more, ...body) => el('section', { class: `dash-card dash-card--${name}` },
        el('header', { class: 'dash-card__head' }, icon(iconName, 'icon--sm'), el('h2', { class: 'dash-card__title', text: title }), more),
        ...body);
    const link = (label, run) => el('button', { class: 'dash-card__more', type: 'button', text: label, onclick: run });
    const openApp = (id) => link(t('dash.open'), () => desk.open(id));
    const pill = (text, kind = '') => el('span', { class: `dash-pill${kind ? ` dash-pill--${kind}` : ''}`, text });
    const row = (label, side) => el('div', { class: 'dash-row' }, el('span', { class: 'dash-row__label', text: label, title: label }), side);
    const empty = (text) => el('p', { class: 'dash-empty', text });
    const bar = (pct) => el('div', { class: 'dash-bar', role: 'progressbar', 'aria-valuemin': '0', 'aria-valuemax': '100', 'aria-valuenow': String(pct) },
        el('i', { style: `width:${pct}%` }));

    // --- Banner ------------------------------------------------------------

    const hello = el('h1', { class: 'dash-hero__hello', dataset: { clock: '' } });
    const summary = el('p', { class: 'dash-hero__sub' });
    const time = el('time', { class: 'dash-hero__time' });
    const date = el('span', { class: 'dash-hero__date', dataset: { clock: '' } });
    const magnet = el('input', { class: 'input', type: 'text', spellcheck: 'false', placeholder: t('home.magnetPlaceholder'), 'aria-label': t('home.w.magnet') });
    const paste = el('form', { class: 'dash-hero__paste', hidden: true }, magnet,
        el('button', { class: 'btn btn--primary', type: 'submit' }, icon('download', 'icon--sm'), t('home.magnetGo')));
    paste.addEventListener('submit', async (event) => {
        event.preventDefault();
        const value = magnet.value.trim();
        if (!value) return;
        try {
            await api.torrentAdd(value);
            magnet.value = '';
            paste.hidden = true;
            toast(t('home.magnetAdded'));
        } catch (err) {
            toast(errorMessage(err), 'error');
        }
    });
    const action = (iconName, label, run, primary = false) => el('button', {
        class: `btn ${primary ? 'btn--primary' : 'dash-hero__btn'}`, type: 'button', onclick: run,
    }, icon(iconName, 'icon--sm'), label);
    const hero = el('section', { class: 'dash-hero' },
        el('div', { class: 'dash-hero__main' }, hello, summary,
            el('div', { class: 'dash-hero__actions' },
                action('plus', t('home.w.magnet'), () => { paste.hidden = !paste.hidden; if (!paste.hidden) magnet.focus(); }, true),
                action('package', t('home.w.maker'), () => desk.open('maker')),
                action('folder', t('dash.share'), () => { location.hash = 'partages'; })),
            paste),
        el('div', { class: 'dash-hero__clock' }, time, date));

    // --- Cards ---------------------------------------------------------------

    const slots = {
        series: el('div', { class: 'dash-slot' }),
        notices: el('div', { class: 'dash-slot' }),
        goals: el('div', { class: 'dash-slot' }),
        seasons: el('div', { class: 'dash-slot' }),
        dups: el('div', { class: 'dash-slot' }),
        wishes: el('div', { class: 'dash-slot' }),
        apps: el('div', { class: 'dash-apps' }),
    };
    const readAll = link(t('dash.readAll'), async () => {
        try {
            await api.notificationsRead();
            await refresh();
        } catch (err) {
            toast(errorMessage(err), 'error');
        }
    });
    const unread = pill('', 'info');
    const noticesTitle = el('span', { class: 'dash-card__count' }, unread);

    root.replaceChildren(hero, el('div', { class: 'dash-grid' },
        card('series', 'tv', t('home.w.series'), openApp('series'), slots.series),
        card('notices', 'bell', t('notif.title'), el('span', { class: 'dash-card__tools' }, noticesTitle, readAll), slots.notices),
        card('goals', 'gauge', t('home.w.goals'), openApp('goals'), slots.goals),
        card('seasons', 'layers', t('home.w.seasons'), openApp('seasons'), slots.seasons),
        card('dups', 'copy', t('home.w.duplicates'), openApp('duplicates'), slots.dups),
        card('wishes', 'wish', t('nav.wishes'), link(t('dash.open'), () => { location.hash = 'demandes'; }), slots.wishes),
        card('apps', 'grid', t('dash.apps'),
            el('button', { class: 'btn btn--primary btn--sm dash-card__desk', type: 'button', onclick: () => desk.show() },
                icon('home', 'icon--sm'), t('dash.toDesktop')),
            slots.apps)));

    // --- Filling -------------------------------------------------------------

    function fillSeries(follows) {
        const items = follows?.items ?? [];
        if (!items.length) {
            slots.series.replaceChildren(empty(t('dash.noSeries')));
            return;
        }
        const ordered = [...items].sort((a, b) => (b.fresh || 0) - (a.fresh || 0));
        const posters = ordered.slice(0, POSTERS).map((f) => el('button', {
            class: 'dash-poster', type: 'button', title: f.title, onclick: () => desk.open('series'),
        },
        cover(f.cover, 'serie', f.title, 'dash-poster__cover'),
        f.fresh > 0 && el('span', { class: 'dash-poster__tag', text: t('dash.new') }),
        el('span', { class: 'dash-poster__meta', text: f.latest?.episode ?? (f.show?.status ? t(`series.status.${f.show.status}`) : ' ') })));
        const upcoming = items.filter((f) => f.show?.next?.date && daysUntil(f.show.next.date) >= 0)
            .sort((a, b) => a.show.next.date.localeCompare(b.show.next.date))
            .slice(0, UPCOMING);
        slots.series.replaceChildren(
            el('div', { class: 'dash-posters' }, ...posters),
            upcoming.length > 0 && el('p', { class: 'dash-label', text: t('dash.upcoming') }),
            ...upcoming.map((f) => row(f.title, el('span', { class: 'dash-muted', text: airLabel(f.show.next) }))));
    }

    function fillNotices(reply) {
        const items = reply?.items ?? [];
        const count = items.filter((n) => !n.read).length;
        unread.textContent = String(count);
        unread.hidden = count === 0;
        readAll.hidden = count === 0;
        if (!items.length) {
            slots.notices.replaceChildren(empty(t('notif.empty')));
            return;
        }
        slots.notices.replaceChildren(el('ul', { class: 'dash-notices' }, ...items.slice(0, NOTICES).map((n) => el('li', {},
            el('button', { class: `dash-notice${n.read ? '' : ' dash-notice--unread'}`, type: 'button', onclick: () => follow(n.link) },
                el('span', { class: 'dash-notice__icon' }, icon(KIND_ICONS[n.kind] ?? 'info', 'icon--sm')),
                el('span', { class: 'dash-notice__body' },
                    el('span', { class: 'dash-notice__text', text: noticeText(n), title: noticeText(n) }),
                    el('span', { class: 'dash-muted', text: ago(n.at), dataset: { clock: '' } })))))));
    }

    function fillGoals(goals) {
        const items = (goals?.items ?? []).filter((i) => i.seeding)
            .sort((a, b) => Number(a.reached) - Number(b.reached) || b.progress - a.progress);
        if (!items.length) {
            slots.goals.replaceChildren(empty(t('dash.noGoals')));
            return;
        }
        const number = (n) => n.toLocaleString(locale(), { maximumFractionDigits: 1 });
        slots.goals.replaceChildren(...items.slice(0, ROWS).map((i) => el('div', { class: 'dash-goal' },
            row(i.name, i.reached
                ? pill(t('goals.reached'), 'ok')
                : el('span', { class: 'dash-muted', text: i.target?.ratio > 0 ? t('dash.ratio', { n: number(i.ratio), target: number(i.target.ratio) }) : `${Math.round(i.progress * 100)} %` })),
            bar(Math.round(Math.min(1, i.progress) * 100)))));
    }

    function fillSeasons(report) {
        const rows = [];
        for (const show of report ?? []) {
            for (const s of show.seasons ?? []) {
                const ready = s.available?.length ?? 0;
                const missing = s.missing?.length ?? 0;
                if (!ready && !missing) continue;
                rows.push({ label: `${show.title} · S${s.season}`, ready, missing });
            }
        }
        if (!rows.length) {
            slots.seasons.replaceChildren(empty(t('dash.seasonsDone')));
            return;
        }
        rows.sort((a, b) => b.ready - a.ready);
        slots.seasons.replaceChildren(...rows.slice(0, ROWS + 1).map((r) => row(r.label, r.ready
            ? pill(t('dash.ready', { n: r.ready }), 'warn')
            : el('span', { class: 'dash-muted', text: plural('dash.missing', r.missing) }))));
    }

    function fillDuplicates(groups) {
        const list = groups ?? [];
        if (!list.length) {
            slots.dups.replaceChildren(empty(t('dash.noDuplicates')));
            return;
        }
        const bytes = list.reduce((s, g) => s + (g.reclaimable_bytes || 0), 0);
        slots.dups.replaceChildren(
            el('strong', { class: 'dash-big', text: formatBytes(bytes) }),
            el('p', { class: 'dash-muted', text: plural('dash.reclaim', list.length, { titles: list.slice(0, 2).map((g) => g.title).join(', ') }) }));
    }

    function fillWishes(wishes) {
        const list = [...(wishes ?? [])].sort((a, b) => Number(Boolean(b.available)) - Number(Boolean(a.available)) || Number(b.mine) - Number(a.mine));
        if (!list.length) {
            slots.wishes.replaceChildren(empty(t('dash.noWishes')));
            return;
        }
        slots.wishes.replaceChildren(...list.slice(0, ROWS).map((w) => row(w.title, w.available
            ? pill(t('dash.available'), 'ok')
            : el('span', { class: 'dash-muted', text: plural('dash.askers', w.by?.length ?? 1) }))));
    }

    function fillApps() {
        const apps = desk.apps().filter((a) => !AS_CARDS.includes(a.id)).slice(0, APPS);
        slots.apps.replaceChildren(...apps.map((a) => el('button', { class: 'dash-app', type: 'button', onclick: () => desk.open(a.id) },
            el('span', { class: 'os-icon__tile dash-app__tile', dataset: { app: a.id } }, icon(a.icon)),
            el('span', { class: 'dash-app__label', text: a.title }))));
    }

    function fillHero(notices, torrents) {
        const hour = new Date().getHours();
        const greeting = t(hour >= 5 && hour < 18 ? 'dash.morning' : 'dash.evening');
        hello.textContent = pseudo ? `${greeting} ${pseudo}` : greeting;
        const parts = [];
        const count = (notices?.items ?? []).filter((n) => !n.read).length;
        if (count) parts.push(plural('dash.sumNotices', count));
        const active = (torrents ?? []).filter((i) => ACTIVE.includes(i.state)).length;
        parts.push(active ? plural('dash.sumDownloads', active) : t('dash.sumIdle'));
        summary.textContent = parts.join(' · ');
    }

    function tick() {
        const now = new Date();
        time.textContent = now.toLocaleTimeString(locale(), { hour: '2-digit', minute: '2-digit' });
        date.textContent = now.toLocaleDateString(locale(), { weekday: 'long', day: 'numeric', month: 'long' });
    }

    /** One failed call leaves its card as it was; the others still fill. */
    async function refresh() {
        if (busy) return;
        busy = true;
        const ask = (run) => run().catch(() => undefined);
        try {
            if (!pseudo) pseudo = (await ask(() => api.authState()))?.session?.pseudo ?? '';
            const [follows, notices, goals, seasons, dups, wishes, torrents] = await Promise.all([
                ask(api.follows), ask(api.notifications), ask(api.goals), ask(api.followsSeasons),
                ask(api.duplicates), ask(api.wishes), ask(api.torrents),
            ]);
            tick();
            fillHero(notices, torrents);
            if (follows) fillSeries(follows);
            if (notices) fillNotices(notices);
            if (goals) fillGoals(goals);
            if (seasons) fillSeasons(seasons);
            if (dups) fillDuplicates(dups);
            if (wishes) fillWishes(wishes);
            fillApps();
        } finally {
            busy = false;
        }
    }

    tick();
    fillApps();
    return { refresh, tick, fillApps };
}
