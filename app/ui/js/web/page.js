/**
 * Server web page: what changes in the interface when it is
 * served by a server (Docker, NAS, Linux), see backend.js.
 *  - No account yet: the first-start wizard (setup.js).
 *  - Sign-in: the server's account, locked; no account creation
 *    or backup to restore on this screen.
 *  - Banner: server name, signed-in account.
 *  - Settings: "Server" (the servers of a PC) and VPN are hidden;
 *    "This server" drives the server itself (this-server.js). The
 *    account is changed here when the server is standalone, in the
 *    app when an app is linked to it.
 */
import { t } from '../i18n.js';
import { WEB_HIDDEN_SETTINGS } from '../api.js';
import { el, icon } from '../ui.js';
import { webServer } from './backend.js';
import { initThisServer, PAGE } from './this-server.js';

const HIDDEN_LINKS = WEB_HIDDEN_SETTINGS.map((id) => `[data-target="${id}"]`);

export function initWebPage() {
    const root = document.documentElement;
    const server = webServer();
    const standalone = server.mode === 'autonome';
    document.title = `Veldra Mesh · ${server.nom || t('web.server')}`;
    document.head.append(el('link', { rel: 'stylesheet', href: 'css/web.css' }));
    const style = document.createElement('style');
    style.textContent = `html[data-web] ${HIDDEN_LINKS.join(', html[data-web] ')} { display: none !important; }`;
    document.head.append(style);

    if (server.mode === 'vide') {
        root.dataset.setup = '';
        import('./setup.js').then(({ runSetup }) => runSetup());
    }

    const banner = document.createElement('div');
    banner.className = 'web-banner';
    const name = document.createElement('strong');
    name.textContent = t('web.banner', { name: server.nom || t('web.server') });
    const who = document.createElement('span');
    banner.append(name, who);
    document.body.prepend(banner);
    const showWho = () => {
        const s = webServer();
        who.textContent = s.connecte && s.compte ? t('web.who', { pseudo: s.compte.pseudo }) : t(s.acces === 'public' ? 'web.public' : 'web.local');
    };
    showWho();

    // Sign-in screen: the server and what its page allows.
    const title = document.querySelector('#auth .auth__title');
    if (title) {
        title.removeAttribute('data-i18n');
        title.textContent = t('web.title', { name: server.nom || t('web.server') });
    }
    const points = document.querySelector('#auth .auth__points');
    if (points) {
        ['#i-server', '#i-key', '#i-shield'].forEach((href, i) => points.querySelectorAll('use')[i]?.setAttribute('href', href));
        points.querySelectorAll('[data-i18n]').forEach((node, i) => {
            const key = ['web.point1', standalone ? 'web.point2Standalone' : 'web.point2', 'web.point3'][i];
            if (key) {
                node.removeAttribute('data-i18n');
                node.textContent = t(key);
            }
        });
    }

    // Sign-in form: the server's account.
    const form = document.getElementById('form-login');
    if (form) {
        const pseudo = form.elements.pseudo;
        const account = server.compte;
        pseudo.value = account?.pseudo ?? '';
        pseudo.readOnly = true;
        pseudo.removeAttribute('list');
        const remember = form.querySelector('[data-i18n="auth.remember"]');
        if (remember) remember.textContent = t('web.remember');
        const note = document.createElement('p');
        note.className = account ? 'web-note' : 'alert alert--warning';
        note.textContent = account ? t(standalone ? 'web.sameAccountStandalone' : 'web.sameAccount') : t('web.noAccount');
        form.querySelector('button[type="submit"]')?.after(note);
        if (!account) form.querySelector('button[type="submit"]').disabled = true;
        form.addEventListener('submit', () => {
            const button = form.querySelector('button[type="submit"]');
            if (button) button.textContent = t('web.proving');
        }, true);
    }

    addThisServer();
    adaptAccount(standalone);
    // A server starts by itself: no "start with the PC" switch.
    document.querySelector('[data-autostart]')?.closest('.setting')?.classList.add('web-gone');
    initThisServer();
    root.addEventListener('veldra:web-shown', showWho);
    window.addEventListener('veldra:web-expired', () => { location.reload(); });
}

/** Settings › This server: menu entry and section, in place of "Server". */
function addThisServer() {
    const link = document.querySelector('.settings-nav__link[data-target="s-serveur"]');
    const section = document.getElementById('s-serveur');
    if (!link || !section) return;
    link.after(el('a', { class: 'settings-nav__link', href: '#reglages', dataset: { target: PAGE } },
        icon('server', 'icon--sm'), el('span', { text: t('web.self.title') })));
    section.after(el('section', { class: 'card section', id: PAGE }));
}

/**
 * Settings › Account on the page: no "remember me on this PC", no deletion
 * nor restoring here. Linked to an app, the account is changed in the app.
 */
function adaptAccount(standalone) {
    const section = document.getElementById('s-compte');
    if (!section) return;
    // A class, not `hidden`: the settings pages set `hidden` themselves.
    const gone = (node) => node?.classList.add('web-gone');
    gone(section.querySelector('[data-remember]')?.closest('.section__group'));
    gone(document.querySelector('[data-form="delete"]')?.closest('section'));
    document.querySelectorAll('[data-backup-open]').forEach((b) => gone(b.closest('.section__group')));
    const text = section.querySelector('.section__head .section__text');
    if (text) {
        text.removeAttribute('data-i18n');
        text.textContent = t(standalone ? 'web.account.standalone' : 'web.account.linked');
    }
    if (standalone) return;
    for (const sel of ['[data-form="rename"]', '[data-form="password"]']) gone(section.querySelector(sel));
    gone(document.querySelector('[data-backup]'));
    section.append(el('p', { class: 'alert alert--info' }, icon('info', 'icon--sm'), el('span', { text: t('web.account.linkedNote') })));
}
