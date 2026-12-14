/**
 * Settings › Server › Add › "I have a code": links this app to a server
 * started from its web page (Docker, NAS, Linux), with the 6-digit code
 * shown there (first start or Settings › This server › Link an app). No
 * token to copy: the server hands its direct-connection token over in
 * exchange for the code.
 *
 * Then one account goes on: a standalone server already has its own, the
 * user chooses which one to keep (this app's, or the server's, which then
 * becomes an account of this app). From then on the account is changed in
 * the app only. The password is checked here and never sent in clear.
 */
import { api } from '../api.js';
import { t } from '../i18n.js';
import { el, errorMessage, icon, setLoading, toast } from '../ui.js';
import { field } from './connection.js';

export function linkByCode({ onLinked }) {
    const host = el('input', { class: 'input', autocomplete: 'off', spellcheck: 'false', placeholder: '192.168.1.30' });
    const code = el('input', { class: 'input srv-link__code', inputmode: 'numeric', autocomplete: 'one-time-code', maxlength: '7', placeholder: '123 456' });
    const go = el('button', { class: 'btn btn--primary btn--sm', type: 'button' }, icon('key', 'icon--sm'), el('span', { text: t('srv.link.go') }));
    const form = el('div', { class: 'srv-auth', hidden: true },
        el('p', { class: 'field__help', text: t('srv.link.help') }),
        el('div', { class: 'form form--inline' },
            el('div', { class: 'form__wide' }, field(t('srv.link.host'), host, t('srv.link.hostHelp'))),
            field(t('srv.link.code'), code)),
        el('div', { class: 'row' }, go));
    const toggle = el('button', { class: 'btn btn--ghost btn--sm', type: 'button', 'aria-expanded': 'false' },
        icon('key', 'icon--sm'), el('span', { text: t('srv.link.have') }));
    toggle.addEventListener('click', () => {
        form.hidden = !form.hidden;
        toggle.setAttribute('aria-expanded', String(!form.hidden));
        if (!form.hidden) host.focus();
    });
    const root = el('div', { class: 'srv-link' }, toggle, form);

    go.addEventListener('click', async () => {
        const digits = code.value.replace(/\D/g, '');
        if (!host.value.trim() || digits.length !== 6) {
            toast(t('srv.link.missing'), 'error');
            return;
        }
        setLoading(go, true);
        try {
            const reply = await api.serverLink(host.value.trim(), digits);
            code.value = '';
            const me = await api.accountInfo().catch(() => null);
            const other = reply.mode === 'autonome' && reply.account && reply.account.fingerprint !== me?.fingerprint;
            await chooseAccount(other ? reply.account : null);
            form.hidden = true;
            onLinked?.(reply);
        } catch (err) {
            toast(errorMessage(err), 'error');
        } finally {
            setLoading(go, false);
        }
    });

    return { root };
}

/**
 * Which account goes on after linking. `server`: the standalone server's
 * account when it differs from this app's (null: this app's is sent).
 */
function chooseAccount(server) {
    return new Promise((resolve) => {
        const pick = server ? 'app' : null;
        const ways = server && el('div', { class: 'srv-options srv-options--2', role: 'radiogroup' },
            ...['app', 'server'].map((w) => el('label', { class: 'srv-option' },
                el('input', { type: 'radio', name: 'srv-link-keep', value: w, checked: w === pick }),
                el('span', { class: 'srv-option__title', text: t(`srv.link.keep.${w}`, { pseudo: server.pseudo }) }),
                el('span', { class: 'srv-option__help', text: t(`srv.link.keep.${w}Help`) }))));
        const password = el('input', { class: 'input', type: 'password', autocomplete: 'current-password' });
        const passLabel = el('span', { class: 'field__label', text: t('srv.link.passApp') });
        const status = el('p', { class: 'field__help', role: 'status' });
        const ok = el('button', { class: 'btn btn--primary', type: 'button', text: t('srv.link.confirm') });
        const later = el('button', { class: 'btn btn--ghost', type: 'button', text: t('srv.link.later') });
        const dialog = el('dialog', { class: 'modal', 'aria-label': t('srv.link.title') },
            el('div', { class: 'modal__head' }, el('h2', { class: 'modal__title', text: t('srv.link.title') })),
            el('div', { class: 'modal__body form' },
                el('p', { class: 'muted', text: t(server ? 'srv.link.choose' : 'srv.link.sendApp') }),
                ways,
                el('label', { class: 'field' }, passLabel, password, status)),
            el('div', { class: 'modal__foot' }, later, ok));
        const keep = () => (ways ? dialog.querySelector('input[name="srv-link-keep"]:checked')?.value : 'app');
        ways?.addEventListener('change', () => {
            passLabel.textContent = t(keep() === 'server' ? 'srv.link.passServer' : 'srv.link.passApp');
        });
        const close = () => {
            dialog.close();
            dialog.remove();
            resolve();
        };
        later.addEventListener('click', () => {
            toast(t('srv.link.laterNote'));
            close();
        });
        dialog.addEventListener('cancel', (e) => e.preventDefault());
        ok.addEventListener('click', async () => {
            if (!password.value) { password.focus(); return; }
            setLoading(ok, true);
            try {
                if (keep() === 'server') {
                    const session = await api.serverLinkKeepServer(password.value);
                    toast(t('srv.link.keptServer', { pseudo: session.pseudo }));
                    // The app now runs under that account: start again with it.
                    setTimeout(() => location.reload(), 1500);
                } else {
                    await api.serverLinkKeepApp(password.value);
                    toast(t('srv.link.keptApp'));
                }
                password.value = '';
                close();
            } catch (err) {
                status.textContent = errorMessage(err);
                status.dataset.state = 'error';
            } finally {
                setLoading(ok, false);
            }
        });
        document.body.append(dialog);
        dialog.showModal();
        password.focus();
    });
}
