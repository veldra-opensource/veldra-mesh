/**
 * Newcomer mode (#239). A brand-new account starts with seven careful days:
 * the catalogue is sorted by Trust, "doubtful" sharers and X content are
 * hidden, and every download that holds a program is paused once (the
 * service does that part, see `Settings::newcomer_until`). A welcome window
 * offers a five-step tour; a banner counts the days and lets the person
 * replay the tour or leave the mode. Settings › Display turns it on or off.
 */
import { api } from './api.js';
import { t } from './i18n.js';
import { bindDialog, el, errorMessage, icon, toast } from './ui.js';

const DAY = 86_400;
const DAYS = 7;
const now = () => Math.floor(Date.now() / 1000);

/** Tour steps: what to point at (first visible match) and the icon. */
const STEPS = [
    { key: 'catalogue', icon: 'grid', target: '[data-cat-grid] > *, [data-view="catalogue"] .view-head' },
    { key: 'trust', icon: 'shield', target: '[data-cat-grid] .trust, [data-cat-grid] > *' },
    { key: 'traps', icon: 'alert', target: '.topbar .search, [data-view="catalogue"] .view-head' },
    { key: 'share', icon: 'download', target: 'a[data-view-link="telechargements"]' },
    { key: 'community', icon: 'chat', target: 'a[data-view-link="forum"], a[data-view-link="chat"]' },
];

let settings = null;
let applied = false;

const active = () => Boolean(settings && settings.newcomer_until > now());

async function save(until) {
    const current = await api.settings();
    settings = await api.saveSettings({ ...current, newcomer_until: until });
    render();
    return settings;
}

// --- Welcome window ---

let welcome;
function showWelcome() {
    if (!welcome) {
        welcome = el('dialog', { class: 'modal nv-welcome', 'aria-labelledby': 'nv-title' },
            el('div', { class: 'nv-welcome__hero' },
                el('span', { class: 'nv-welcome__icon' }, icon('star')),
                el('h2', { id: 'nv-title', text: t('nv.welcomeTitle') }),
                el('p', { text: t('nv.welcomeText') })),
            el('div', { class: 'modal__body' },
                el('ol', { class: 'nv-steps' }, STEPS.map((s) => el('li', {},
                    el('span', { class: 'nv-steps__n' }, icon(s.icon)),
                    el('div', {}, el('strong', { text: t(`nv.step.${s.key}`) }), el('span', { text: t(`nv.step.${s.key}.short`) }))))),
                el('p', { class: 'nv-welcome__mode' }, icon('shield', 'icon--sm'), el('span', { text: t('nv.welcomeMode') }))),
            el('div', { class: 'modal__foot nv-welcome__foot' },
                el('small', { text: t('nv.welcomeFoot') }),
                el('div', { class: 'row' },
                    el('button', { class: 'btn btn--ghost', type: 'button', 'data-close': '', text: t('nv.later') }),
                    el('button', { class: 'btn btn--primary', type: 'button', onclick: () => { welcome.close(); startTour(); }, text: t('nv.startTour') }))));
        document.body.append(welcome);
        bindDialog(welcome);
    }
    welcome.showModal();
}

// --- Tour ---

let tour = null;

function endTour() {
    tour?.layer.remove();
    tour?.cleanup();
    tour = null;
}

function place(stepIndex) {
    const step = STEPS[stepIndex];
    const target = [...document.querySelectorAll(step.target)].find((n) => n.getClientRects().length);
    const { ring, card, layer } = tour;
    const r = target?.getBoundingClientRect();
    if (r) {
        target.scrollIntoView({ block: 'nearest' });
        const box = target.getBoundingClientRect();
        Object.assign(ring.style, { left: `${box.left - 6}px`, top: `${box.top - 6}px`, width: `${box.width + 12}px`, height: `${box.height + 12}px` });
        ring.hidden = false;
    } else {
        ring.hidden = true;
    }
    card.replaceChildren(
        el('p', { class: 'nv-tour__count', text: t('nv.stepCount', { n: stepIndex + 1, total: STEPS.length, name: t(`nv.step.${step.key}`) }) }),
        el('h3', { text: t(`nv.step.${step.key}.title`) }),
        el('p', { text: t(`nv.step.${step.key}.text`) }),
        step.key === 'trust' && el('div', { class: 'nv-tour__chips' },
            ['tres_fiable', 'fiable', 'nouveau', 'douteux'].map((rank) => el('span', { class: 'nv-tour__chip', 'data-rank': rank, text: t(`trust.level.${rank}`) }))),
        el('div', { class: 'nv-tour__dots', 'aria-hidden': 'true' }, STEPS.map((_, i) => el('i', { class: i === stepIndex ? 'on' : '' }))),
        el('div', { class: 'nv-tour__foot' },
            el('button', { class: 'link', type: 'button', onclick: endTour, text: t('nv.skip') }),
            stepIndex > 0 && el('button', { class: 'btn btn--ghost', type: 'button', onclick: () => go(stepIndex - 1), text: t('nv.prev') }),
            el('button', {
                class: 'btn btn--primary', type: 'button',
                onclick: () => (stepIndex + 1 < STEPS.length ? go(stepIndex + 1) : (endTour(), toast(t('nv.tourDone')))),
                text: t(stepIndex + 1 < STEPS.length ? 'nv.next' : 'nv.finish'),
            })));
    // Beside the target when there is room, otherwise centered.
    const cw = Math.min(380, window.innerWidth - 32);
    card.style.width = `${cw}px`;
    const ch = card.offsetHeight;
    let left = (window.innerWidth - cw) / 2;
    let top = (window.innerHeight - ch) / 2;
    if (r) {
        const box = ring.getBoundingClientRect();
        if (box.right + 16 + cw < window.innerWidth) left = box.right + 16;
        else if (box.left - 16 - cw > 0) left = box.left - 16 - cw;
        top = Math.min(Math.max(16, box.top), window.innerHeight - ch - 16);
        if (left === (window.innerWidth - cw) / 2) top = Math.min(box.bottom + 16, window.innerHeight - ch - 16);
    }
    Object.assign(card.style, { left: `${left}px`, top: `${top}px` });
    layer.querySelector('.nv-tour__card button.btn--primary')?.focus();
    tour.index = stepIndex;
}

function go(i) {
    if (location.hash !== '#catalogue' && i < 3) location.hash = 'catalogue';
    setTimeout(() => place(i), 250);
}

export function startTour() {
    endTour();
    const ring = el('div', { class: 'nv-tour__ring', hidden: true });
    const card = el('div', { class: 'nv-tour__card', role: 'dialog', 'aria-modal': 'true', 'aria-label': t('nv.tourLabel') });
    const layer = el('div', { class: 'nv-tour' }, ring, card);
    document.body.append(layer);
    const onKey = (e) => { if (e.key === 'Escape') endTour(); };
    const onResize = () => tour && place(tour.index);
    document.addEventListener('keydown', onKey);
    window.addEventListener('resize', onResize);
    tour = { ring, card, layer, index: 0, cleanup: () => { document.removeEventListener('keydown', onKey); window.removeEventListener('resize', onResize); } };
    go(0);
}

// --- Banner, setting, catalogue sort ---

function render() {
    const banner = document.querySelector('[data-newcomer-banner]');
    const toggle = document.querySelector('[data-newcomer-switch]');
    if (toggle) toggle.checked = active();
    if (!banner) return;
    if (!active()) {
        banner.hidden = true;
        banner.replaceChildren();
        return;
    }
    const left = Math.max(1, Math.ceil((settings.newcomer_until - now()) / DAY));
    const day = Math.min(DAYS, DAYS - left + 1);
    banner.replaceChildren(
        el('span', { class: 'nv-banner__icon' }, icon('star')),
        el('div', { class: 'nv-banner__text' },
            el('strong', { text: t('nv.bannerTitle', { day, total: DAYS }) }),
            el('span', { text: t('nv.bannerText') })),
        el('span', { class: 'nv-banner__days', 'aria-hidden': 'true' }, Array.from({ length: DAYS }, (_, i) => el('i', { class: i < day ? 'on' : '' }))),
        el('button', { class: 'btn btn--ghost btn--sm', type: 'button', onclick: startTour, text: t('nv.replay') }),
        el('button', {
            class: 'btn btn--ghost btn--sm', type: 'button',
            onclick: async () => {
                try {
                    await save(0);
                    toast(t('nv.left'));
                    reloadCatalogue();
                } catch (err) {
                    toast(errorMessage(err), 'error');
                }
            },
            text: t('nv.leave'),
        }));
    banner.hidden = false;
}

/** The hidden sharers changed: the catalogue reads its list again. */
function reloadCatalogue() {
    document.dispatchEvent(new Event('catalogue:changed'));
    document.querySelector('[data-cat-filters]')?.dispatchEvent(new Event('input', { bubbles: true }));
}

/** Sorts the catalogue by Trust once, the first time it shows in the mode. */
function sortByTrust() {
    if (applied || !active()) return;
    const form = document.querySelector('[data-cat-filters]');
    const radio = form?.querySelector('input[name="sort"][value="confiance"]');
    const current = form?.querySelector('input[name="sort"]:checked');
    if (!radio || (current && current.value !== 'recent')) return;
    applied = true;
    radio.checked = true;
    form.dispatchEvent(new Event('input', { bubbles: true }));
}

async function refresh() {
    try {
        settings = await api.settings();
    } catch {
        settings = null;
    }
    render();
}

export function initNewcomer() {
    document.addEventListener('account:created', async () => {
        try {
            await save(now() + DAYS * DAY);
            setTimeout(showWelcome, 600);
        } catch {
            /* service not ready: the mode can still be turned on in Settings */
        }
    });
    document.addEventListener('view:show', (event) => {
        if (event.detail === 'catalogue') setTimeout(sortByTrust, 50);
        if (event.detail === 'reglages') render();
    });
    document.addEventListener('settings:changed', refresh);
    document.querySelector('[data-newcomer-switch]')?.addEventListener('change', async (event) => {
        const on = event.currentTarget.checked;
        try {
            await save(on ? now() + DAYS * DAY : 0);
            applied = false;
            toast(t(on ? 'nv.on' : 'nv.left'));
            reloadCatalogue();
        } catch (err) {
            toast(errorMessage(err), 'error');
            render();
        }
    });
    document.querySelector('[data-newcomer-tour]')?.addEventListener('click', startTour);
    refresh();
}
