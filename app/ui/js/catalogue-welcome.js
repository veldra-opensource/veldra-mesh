/**
 * Catalogue welcome banner, for the first days: what is shown first is the
 * Archive.org catalogue (ready at once), the listings of the other Veldra
 * arrive afterwards by themselves. A newcomer who sees only Archive.org works
 * otherwise thinks the rest is missing.
 *
 * Shown for `DAYS` days after the catalogue was first opened on this PC, until
 * "Got it". An installation that already had a catalogue before this banner
 * existed never sees it.
 */
import { api } from './api.js';
import { t } from './i18n.js';
import { el, icon, prefs } from './ui.js';

/** Stored on this PC: { first: seconds, closed: bool }. Never renamed. */
const KEY = 'veldra.catalogue.welcome';
/** Set by every earlier version on its first catalogue display. */
const OLDER_INSTALL_KEY = 'veldra.catalogue.mode';
const DAYS = 7;
/** Network line refreshed every… */
const SYNC_POLL_MS = 30_000;

/**
 * Returns the banner (hidden when not needed). To call before the
 * display modes are restored, which write `OLDER_INSTALL_KEY`.
 */
export function welcomeBanner() {
    const now = Math.floor(Date.now() / 1000);
    let state = prefs.getJson(KEY, null);
    if (!state) {
        state = prefs.get(OLDER_INSTALL_KEY) ? { first: now, closed: true } : { first: now, closed: false };
        prefs.setJson(KEY, state);
    }
    const banner = el('section', { class: 'cat-welcome', role: 'note', dataset: { catWelcome: '' } });
    if (state.closed || now - state.first > DAYS * 24 * 3600) {
        banner.hidden = true;
        return banner;
    }

    const sync = el('p', { class: 'cat-welcome__sync', dataset: { catWelcomeSync: '' } });
    let timer = 0;
    const close = () => {
        clearInterval(timer);
        prefs.setJson(KEY, { ...state, closed: true });
        banner.hidden = true;
    };
    banner.append(
        icon('info', 'cat-welcome__icon'),
        el('div', { class: 'cat-welcome__body' },
            el('h2', { class: 'cat-welcome__title', text: t('cat.welcome.title') }),
            el('p', { text: t('cat.welcome.archive') }),
            el('p', { text: t('cat.welcome.others') }),
            sync),
        el('button', { class: 'btn btn--ghost btn--sm cat-welcome__close', type: 'button', onclick: close },
            t('cat.welcome.close')));

    // How many other Veldra this PC reaches, and when it asks them again.
    const showSync = async () => {
        if (banner.hidden || !banner.offsetParent) return;
        try {
            const s = (await api.scanStatus()).sync ?? {};
            const left = Math.max(0, (s.next ?? 0) - Math.floor(Date.now() / 1000));
            const when = !s.next ? '' : left <= 0 ? t('sync.now')
                : left < 60 ? t('sync.inSec', { n: left }) : t('sync.inMin', { n: Math.ceil(left / 60) });
            const who = s.peers ? t('cat.welcome.peers', { n: s.peers }) : t('cat.welcome.noPeer');
            sync.textContent = when ? `${who} · ${when}` : who;
        } catch {
            /* service busy: next time */
        }
    };
    timer = setInterval(showSync, SYNC_POLL_MS);
    document.addEventListener('view:show', (event) => { if (event.detail === 'catalogue') showSync(); });
    return banner;
}
