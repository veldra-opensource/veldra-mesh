/**
 * First start of a server on its web page, without the app: shown as long
 * as the server has no account. Four steps:
 *  1. Account: create one (username checked on the network, as in the app),
 *     restore a `.veldra` backup, or link an app (6-digit code, valid
 *     10 minutes, typed in the app: Settings › Server › Add › "I have a code").
 *  2. Folders: where downloads go, which folders are shared.
 *  3. Resources and disk sleep.
 *  4. Access and updates.
 * Passwords leave the browser sealed for the server's key (`seal.js`).
 * Steps 2 to 4 can be skipped: everything stays in Settings › This server.
 */
import { api } from '../api.js';
import { t } from '../i18n.js';
import { debounce, el, errorMessage, icon, setLoading, toast } from '../ui.js';
import { relayConfigForm } from '../server/config.js';
import { relayWebPage } from '../server/web-page.js';
import { chooseFiles } from './files.js';
import { webServer, webSetup } from './backend.js';

const MIN_PASSWORD = 10;
const STEPS = ['web.setup.step.account', 'web.setup.step.folders', 'web.setup.step.resources', 'web.setup.step.access'];
const WAYS = ['create', 'restore', 'link'];

const field = (label, input, help) => el('label', { class: 'field' },
    el('span', { class: 'field__label', text: label }), input, help);
const password = (autocomplete = 'new-password') => el('input', { class: 'input', type: 'password', autocomplete, required: true });
const help = () => el('span', { class: 'field__help' });

function say(node, message, ok) {
    node.textContent = message;
    node.dataset.state = ok ? 'ok' : 'error';
}

export function runSetup() {
    let step = 0;
    let state = null;
    const settings = relayConfigForm({ onApplied: () => {}, onDirty: () => {} });
    const webPage = relayWebPage({ withAccount: false });

    const stepper = el('ol', { class: 'web-setup__steps' },
        ...STEPS.map((key, i) => el('li', { dataset: { step: String(i) } }, el('span', { class: 'web-setup__num', text: String(i + 1) }), el('span', { text: t(key) }))));
    const body = el('div', { class: 'web-setup__body' });
    const back = el('button', { class: 'btn btn--ghost', type: 'button', text: t('web.setup.back') });
    const next = el('button', { class: 'btn btn--primary', type: 'button', text: t('web.setup.next') });
    const foot = el('div', { class: 'web-setup__foot' }, back, el('span', { class: 'web-setup__space' }), next);
    const panel = el('div', { class: 'web-setup__card card', role: 'dialog', 'aria-modal': 'true', 'aria-labelledby': 'web-setup-title' },
        el('div', { class: 'web-setup__head' },
            icon('logo', 'web-setup__logo'),
            el('div', {},
                el('h1', { class: 'web-setup__title', id: 'web-setup-title', text: t('web.setup.title', { name: webServer().nom || t('web.server') }) }),
                el('p', { class: 'muted', text: t('web.setup.lead') }))),
        stepper, body, foot);
    const overlay = el('div', { class: 'web-setup' }, panel);
    document.body.append(overlay);

    // --- Step 1: the account ---------------------------------------------------

    let way = 'create';
    const tabs = el('div', { class: 'segmented web-setup__ways', role: 'radiogroup', 'aria-label': t('web.setup.step.account') },
        ...WAYS.map((w) => el('label', {},
            el('input', { type: 'radio', name: 'web-setup-way', value: w, checked: w === way }),
            el('span', { text: t(`web.setup.way.${w}`) }))));
    const wayHelp = el('p', { class: 'muted' });

    const pseudo = el('input', { class: 'input', autocomplete: 'off', maxlength: '24', required: true });
    const pseudoHelp = help();
    const pass = password();
    const confirm = password();
    const passHelp = help();
    const terms = el('input', { type: 'checkbox' });
    const create = el('div', { class: 'form' },
        field(t('field.pseudo'), pseudo, pseudoHelp),
        el('div', { class: 'form form--inline' }, field(t('field.password'), pass), field(t('field.confirm'), confirm)),
        passHelp,
        el('label', { class: 'check' }, terms, el('span', { text: t('auth.terms') })));
    say(passHelp, t('web.setup.passwordHelp', { n: MIN_PASSWORD }), true);
    const checkPseudo = debounce(async () => {
        const value = pseudo.value.trim();
        if (!value) return;
        try {
            await webSetup.checkPseudo(value);
            say(pseudoHelp, t('auth.pseudoFree'), true);
        } catch (err) {
            say(pseudoHelp, errorMessage(err), false);
        }
    }, 400);
    pseudo.addEventListener('input', checkPseudo);

    let file = null;
    const fileName = el('code', { class: 'code break', hidden: true });
    const pick = el('button', { class: 'btn btn--ghost', type: 'button', text: t('backup.pick') });
    const backupPass = password('off');
    const accountPass = password('off');
    accountPass.required = false;
    const restoreHelp = help();
    const restore = el('div', { class: 'form' },
        el('div', { class: 'field' }, el('span', { class: 'field__label', text: t('backup.file') }), el('div', { class: 'row' }, pick, fileName)),
        field(t('backup.password'), backupPass),
        field(t('web.setup.accountPassword'), accountPass, el('span', { class: 'field__help', text: t('web.setup.accountPasswordHelp') })),
        restoreHelp);
    pick.addEventListener('click', async () => {
        const [chosen] = await chooseFiles({ accept: '.veldra' });
        if (!chosen) return;
        file = chosen;
        fileName.textContent = chosen.name;
        fileName.hidden = false;
    });

    const code = el('strong', { class: 'web-code', text: '— — —' });
    const codeLeft = el('p', { class: 'field__help' });
    const showCode = el('button', { class: 'btn btn--primary btn--sm', type: 'button' }, icon('key', 'icon--sm'), el('span', { text: t('web.link.show') }));
    const linkState = el('p', { class: 'muted', role: 'status' });
    const appPass = password('current-password');
    const appPassBox = el('div', { class: 'form', hidden: true },
        field(t('web.setup.appPassword'), appPass, el('span', { class: 'field__help', text: t('web.setup.appPasswordHelp') })));
    const link = el('div', { class: 'form' },
        el('ol', { class: 'web-steps' },
            el('li', { text: t('web.link.step1') }),
            el('li', { text: t('web.link.step2', { address: location.host }), dataset: { moving: '' } }),
            el('li', { text: t('web.link.step3') })),
        el('div', { class: 'row' }, showCode),
        el('div', { class: 'web-code-box' }, code, codeLeft),
        linkState, appPassBox);
    let watch = null;
    let until = 0;
    showCode.addEventListener('click', async () => {
        setLoading(showCode, true);
        try {
            const reply = await webSetup.code();
            code.textContent = `${reply.code.slice(0, 3)} ${reply.code.slice(3)}`;
            until = Date.now() / 1000 + (reply.expires_in ?? 600);
            say(linkState, t('web.setup.waiting'), true);
            waitForApp();
        } catch (err) {
            toast(errorMessage(err), 'error');
        } finally {
            setLoading(showCode, false);
        }
    });

    /** Rereads the server every 3 s until the app has sent its account. */
    function waitForApp() {
        clearInterval(watch);
        watch = setInterval(async () => {
            const secs = Math.max(0, Math.round(until - Date.now() / 1000));
            codeLeft.textContent = secs ? t('web.link.left', { min: Math.floor(secs / 60), sec: String(secs % 60).padStart(2, '0') }) : t('web.link.expired');
            if (!secs) code.textContent = '— — —';
            const s = await webSetup.refresh().catch(() => null);
            if (s?.compte) {
                clearInterval(watch);
                code.textContent = '✓';
                codeLeft.textContent = '';
                say(linkState, t('web.setup.linked', { pseudo: s.compte.pseudo }), true);
                appPassBox.hidden = false;
                appPass.focus();
                tabs.querySelectorAll('input').forEach((r) => { r.disabled = true; });
            } else if (!secs) clearInterval(watch);
        }, 3000);
    }

    const forms = { create, restore, link };
    const accountStep = el('div', { class: 'form' }, tabs, wayHelp, create, restore, link);
    tabs.addEventListener('change', (e) => {
        way = e.target.value;
        drawWay();
    });
    function drawWay() {
        for (const w of WAYS) forms[w].hidden = w !== way;
        wayHelp.textContent = t(`web.setup.wayHelp.${way}`);
        next.textContent = t(way === 'link' ? 'web.setup.signIn' : 'web.setup.next');
    }

    async function doAccount() {
        if (way === 'create') {
            const problem = (!pseudo.value.trim() && t('web.setup.pseudoMissing')) ||
                (pass.value.length < MIN_PASSWORD && t('auth.passwordTooShort', { n: MIN_PASSWORD })) ||
                (pass.value !== confirm.value && t('auth.passwordsDiffer')) ||
                (!terms.checked && t('web.setup.termsMissing'));
            if (problem) { say(passHelp, problem, false); return false; }
            await webSetup.create(pseudo.value.trim(), pass.value);
            pass.value = '';
            confirm.value = '';
            return true;
        }
        if (way === 'restore') {
            if (!file || !backupPass.value) { say(restoreHelp, t('web.setup.restoreMissing'), false); return false; }
            try {
                const reply = await webSetup.restore(file, backupPass.value, accountPass.value);
                applyDisplay(reply);
            } catch (err) {
                say(restoreHelp, errorMessage(err), false);
                return false;
            }
            backupPass.value = '';
            accountPass.value = '';
            return true;
        }
        if (appPassBox.hidden) { say(linkState, t('web.setup.codeFirst'), false); return false; }
        if (!appPass.value) { appPass.focus(); return false; }
        await webSetup.signIn(appPass.value);
        appPass.value = '';
        return true;
    }

    // --- Steps 2 to 4: the server's settings ---------------------------------------

    const downloadDir = el('code', { class: 'code break' });
    const browse = el('button', { class: 'btn btn--ghost btn--sm', type: 'button' }, icon('folder', 'icon--sm'), el('span', { text: t('web.setup.browse') }));
    const sharesBox = el('div', { hidden: true }, settings.parts.dossiers);
    browse.addEventListener('click', async () => {
        try {
            const dir = await webSetup.pickFolder();
            if (!dir) return;
            const current = await webSetup.settingsGet();
            await webSetup.settingsPut({ ...current, download_dir: dir });
            downloadDir.textContent = dir;
        } catch (err) {
            toast(errorMessage(err), 'error');
        }
    });
    const foldersStep = el('div', { class: 'form' },
        el('p', { class: 'muted', text: t('web.setup.foldersLead') }),
        el('div', { class: 'field' }, el('span', { class: 'field__label', text: t('web.setup.downloads') }),
            el('div', { class: 'row' }, downloadDir, browse)),
        sharesBox);
    const resourcesStep = el('div', { class: 'form' },
        el('p', { class: 'muted', text: t('web.setup.resourcesLead') }),
        settings.parts.ressources, settings.parts.veille);
    const accessStep = el('div', { class: 'form' },
        el('p', { class: 'muted', text: t('web.setup.accessLead') }),
        webPage.root,
        el('h3', { class: 'section__group-title', text: t('srv.update.how') }), settings.parts.maj);

    async function loadServer() {
        try {
            state = await api.serverState();
            settings.fill(state, true);
            webPage.show(state, { kind: 'direct', host: location.hostname });
            sharesBox.hidden = !state.folders;
            const current = await webSetup.settingsGet();
            downloadDir.textContent = current.download_dir || '—';
        } catch (err) {
            toast(errorMessage(err), 'error');
        }
    }

    const panels = [accountStep, foldersStep, resourcesStep, accessStep];
    body.append(...panels);

    function draw() {
        panels.forEach((p, i) => { p.hidden = i !== step; });
        stepper.querySelectorAll('li').forEach((li, i) => {
            li.classList.toggle('is-done', i < step);
            li.setAttribute('aria-current', String(i === step));
        });
        back.hidden = step < 2;
        if (step === 0) drawWay();
        else next.textContent = t(step === panels.length - 1 ? 'web.setup.finish' : 'web.setup.next');
    }

    back.addEventListener('click', () => {
        step = Math.max(1, step - 1);
        draw();
    });
    next.addEventListener('click', async () => {
        setLoading(next, true);
        try {
            if (step === 0) {
                if (!(await doAccount())) return;
                clearInterval(watch);
                await loadServer();
            } else if (step === panels.length - 1) {
                await finish();
                return;
            }
            step += 1;
            draw();
        } catch (err) {
            toast(errorMessage(err), 'error');
        } finally {
            setLoading(next, false);
        }
    });

    /** Sends the settings (the server restarts its relay), then opens the page. */
    async function finish() {
        if (settings.changes() > 0 && !(await settings.apply(next))) return;
        body.replaceChildren(el('div', { class: 'web-setup__done' },
            icon('check-circle', 'web-setup__done-icon'),
            el('h2', { text: t('web.setup.done') }),
            el('p', { class: 'muted', text: t('web.setup.doneLead') })));
        foot.hidden = true;
        stepper.querySelectorAll('li').forEach((li) => li.classList.add('is-done'));
        // The relay restarts with its new settings: wait until it answers.
        await new Promise((resolve) => { setTimeout(resolve, 3000); });
        for (let i = 0; i < 40; i += 1) {
            if (await webSetup.refresh().then(() => true, () => false)) break;
            await new Promise((resolve) => { setTimeout(resolve, 1500); });
        }
        location.reload();
    }

    draw();
    pseudo.focus();
}

/** Display preferences and language of a restored backup, kept by this browser. */
function applyDisplay(reply) {
    try {
        for (const [key, value] of Object.entries(reply?.display ?? {})) {
            if (/^(veldra|home|boutique)\./.test(key) && typeof value === 'string') localStorage.setItem(key, value);
        }
        if (reply?.interface) localStorage.setItem('veldra.web.interface', JSON.stringify(reply.interface));
    } catch { /* storage unavailable */ }
}
