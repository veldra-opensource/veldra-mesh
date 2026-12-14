/**
 * Server web page › Settings › This server: the server drives itself,
 * without the app. The same tabs as the app's Settings › Server (overview,
 * sharing, resources and sleep, access, updates, security, log), built
 * from the same pieces (`../server/`), plus the account of the page and
 * "Link an app" (a 6-digit code, valid 10 minutes, typed in the app:
 * Settings › Server › Add › "I have a code").
 *
 * Its alerts go to the page's bell, and optionally to a webhook (ntfy,
 * Gotify, Discord, Telegram): the server sends them itself, with the texts
 * of the page's language, given with the setting.
 */
import { api } from '../api.js';
import { t } from '../i18n.js';
import { el, errorMessage, formatDate, icon, setLoading, toast } from '../ui.js';
import { relayConfigForm } from '../server/config.js';
import { relayOverview } from '../server/overview.js';
import { relayTorznab } from '../server/torznab.js';
import { relayUpdates } from '../server/update.js';
import { relayAlerts } from '../server/alerts.js';
import { relayWebPage } from '../server/web-page.js';
import { webServer } from './backend.js';

export const PAGE = 's-ce-serveur';
const REFRESH_MS = 30_000;
const TAB_KEY = 'veldra.ceServeurOnglet';
const TABS = [
    ['vue', 'gauge', 'srv.tab.vue'],
    ['partage', 'layers', 'srv.tab.partage'],
    ['ressources', 'clock', 'srv.tab.ressources'],
    ['acces', 'globe', 'srv.tab.acces'],
    ['maj', 'package', 'srv.tab.update'],
    ['securite', 'shield', 'srv.tab.security'],
    ['compte', 'user', 'web.self.tabAccount'],
    ['journal', 'cat-logiciel', 'srv.tab.log'],
];
/** Alerts the server can raise about itself (`server::alerts::Watch`). */
const ALERT_TEXTS = ['serveur_disque', 'serveur_maj_ok', 'serveur_maj_echec', 'serveur_maj_annulee', 'serveur_revenu', 'serveur_hors_ligne'];
const HOOKS = ['ntfy', 'gotify', 'discord', 'telegram'];

function storedTab() {
    try {
        const v = localStorage.getItem(TAB_KEY);
        return TABS.some(([k]) => k === v) ? v : 'vue';
    } catch {
        return 'vue';
    }
}

function card(iconName, title, lead, ...children) {
    return el('section', { class: 'srv-card' },
        el('div', { class: 'srv-card__head' },
            el('h3', { class: 'srv-card__title' }, icon(iconName, 'icon--sm'), el('span', { text: title }))),
        lead && el('p', { class: 'srv-card__lead', text: lead }),
        ...children);
}

const wrap = (root) => el('section', { class: 'srv-card srv-card--block' }, root);

/** The connection the server pieces expect: this server, in direct connection. */
function self() {
    const s = webServer();
    return { id: 'ce-serveur', kind: 'direct', type: s.type || 'docker', host: location.hostname, name: s.nom };
}

/** "Link an app": shows a code and how long it stays valid. */
export function linkCard() {
    const code = el('strong', { class: 'web-code', text: '— — —' });
    const left = el('p', { class: 'field__help' });
    const button = el('button', { class: 'btn btn--primary btn--sm', type: 'button' }, icon('key', 'icon--sm'), el('span', { text: t('web.link.show') }));
    const box = el('div', { class: 'web-code-box', hidden: true }, code, left);
    let timer = null;

    function countdown(until) {
        clearInterval(timer);
        const tick = () => {
            const secs = Math.max(0, Math.round(until - Date.now() / 1000));
            if (secs === 0) {
                clearInterval(timer);
                code.textContent = '— — —';
                left.textContent = t('web.link.expired');
                return;
            }
            left.textContent = t('web.link.left', { min: Math.floor(secs / 60), sec: String(secs % 60).padStart(2, '0') });
        };
        tick();
        timer = setInterval(tick, 1000);
    }

    button.addEventListener('click', async () => {
        setLoading(button, true);
        try {
            const reply = await api.thisServerCode();
            code.textContent = `${reply.code.slice(0, 3)} ${reply.code.slice(3)}`;
            box.hidden = false;
            countdown(Date.now() / 1000 + (reply.expires_in ?? 600));
        } catch (err) {
            toast(errorMessage(err), 'error');
        } finally {
            setLoading(button, false);
        }
    });

    // Linking goes through the direct connection: say so when it is off.
    const off = el('p', { class: 'field__help', hidden: true, text: t('web.link.noDirect') });
    fetch('/web/etat').then((r) => r.json()).then((s) => {
        if (s.direct === false) {
            button.disabled = true;
            off.hidden = false;
        }
    }).catch(() => {});

    const root = card('key', t('web.link.title'), t('web.link.lead'),
        el('ol', { class: 'web-steps' },
            el('li', { text: t('web.link.step1') }),
            el('li', { text: t('web.link.step2', { address: location.host }), dataset: { moving: '' } }),
            el('li', { text: t('web.link.step3') })),
        el('div', { class: 'row' }, button), off, box);
    return { root, stop: () => clearInterval(timer) };
}

/** Webhook: where the server also sends its alerts. */
function webhookCard() {
    const kind = el('select', { class: 'input select' }, ...HOOKS.map((k) => new Option(t(`web.hook.kind.${k}`), k)));
    const url = el('input', { class: 'input', type: 'url', spellcheck: 'false', autocomplete: 'off' });
    const token = el('input', { class: 'input', type: 'password', spellcheck: 'false', autocomplete: 'off' });
    const chat = el('input', { class: 'input', spellcheck: 'false', autocomplete: 'off' });
    const on = el('input', { type: 'checkbox' });
    const label = (key) => el('span', { class: 'field__label', text: t(key) });
    const urlField = el('label', { class: 'field' }, label('web.hook.url'), url);
    const urlHelp = el('span', { class: 'field__help' });
    urlField.append(urlHelp);
    const tokenField = el('label', { class: 'field' }, label('web.hook.token'), token);
    const chatField = el('label', { class: 'field' }, label('web.hook.chat'), chat);
    const save = el('button', { class: 'btn btn--primary btn--sm', type: 'button', text: t('web.hook.save') });
    const test = el('button', { class: 'btn btn--ghost btn--sm', type: 'button', text: t('web.hook.test') });
    const fields = el('div', { class: 'form' }, el('label', { class: 'field' }, label('web.hook.kind'), kind), urlField, tokenField, chatField,
        el('div', { class: 'row' }, save, test));
    const root = card('bell', t('web.hook.title'), t('web.hook.lead'),
        el('label', { class: 'setting switch' },
            el('span', { class: 'setting__label', text: t('web.hook.switch') }),
            el('span', { class: 'setting__help', text: t('web.hook.switchHelp') }),
            el('span', { class: 'setting__control' }, on)),
        fields);
    let current = null;

    function draw() {
        const k = kind.value;
        fields.hidden = !on.checked;
        urlField.hidden = k === 'telegram';
        tokenField.hidden = !['gotify', 'telegram'].includes(k);
        chatField.hidden = k !== 'telegram';
        urlHelp.textContent = t(`web.hook.urlHelp.${k}`);
        test.disabled = !current?.webhook;
    }

    /** Alert texts in the page's language, filled in by the server. */
    function texts() {
        const out = Object.fromEntries(ALERT_TEXTS.map((k) => [k, t(`notif.${k}`)]));
        out.essai = t('web.hook.testText', { name: webServer().nom || t('web.server') });
        return out;
    }

    async function store(webhook) {
        setLoading(save, true);
        try {
            current = await api.thisServerAlertsSave({ ...(current ?? {}), webhook, texts: texts() });
            toast(t(webhook ? 'web.hook.saved' : 'web.hook.removed'));
        } catch (err) {
            toast(errorMessage(err), 'error');
        } finally {
            setLoading(save, false);
            draw();
        }
    }

    kind.addEventListener('change', draw);
    on.addEventListener('change', () => {
        draw();
        if (!on.checked && current?.webhook) store(null);
    });
    save.addEventListener('click', () => {
        const hook = { kind: kind.value, url: url.value.trim(), token: token.value.trim(), chat: chat.value.trim() };
        if (hook.kind !== 'telegram' && !/^https?:\/\//.test(hook.url)) {
            toast(t('web.hook.badUrl'), 'error');
            url.focus();
            return;
        }
        if (hook.kind === 'telegram' && (!hook.token || !hook.chat)) {
            toast(t('web.hook.telegramMissing'), 'error');
            return;
        }
        store(hook);
    });
    test.addEventListener('click', async () => {
        setLoading(test, true);
        try {
            await api.thisServerAlertsTest();
            toast(t('web.hook.tested'));
        } catch (err) {
            toast(errorMessage(err), 'error');
        } finally {
            setLoading(test, false);
        }
    });

    async function load() {
        try {
            current = await api.thisServerAlerts();
            const w = current.webhook;
            on.checked = Boolean(w);
            if (w) {
                kind.value = w.kind;
                url.value = w.kind === 'telegram' ? '' : w.url;
                token.value = w.token ?? '';
                chat.value = w.chat ?? '';
            }
            // The texts follow the page's language.
            if (w && JSON.stringify(current.texts ?? {}) !== JSON.stringify(texts())) {
                current = await api.thisServerAlertsSave({ ...current, texts: texts() });
            }
        } catch { /* shown again on the next display */ }
        draw();
    }

    draw();
    return { root, load };
}

/** Account of the page: the server's own, or the app's. */
function accountCard() {
    const pseudo = el('dd');
    const fingerprint = el('dd', { class: 'mono break' });
    const mode = el('dd');
    const since = el('dd');
    const note = el('p', { class: 'field__help' });
    const manage = el('button', { class: 'btn btn--ghost btn--sm', type: 'button' }, icon('user', 'icon--sm'), el('span', { text: t('web.self.manage') }));
    manage.addEventListener('click', () => document.dispatchEvent(new CustomEvent('settings:page', { detail: 's-compte' })));
    const root = card('user', t('web.self.account'), '',
        el('dl', { class: 'kv' },
            el('dt', { text: t('field.pseudo') }), pseudo,
            el('dt', { text: t('set.fingerprint') }), fingerprint,
            el('dt', { text: t('web.self.mode') }), mode,
            el('dt', { text: t('web.self.since') }), since),
        note, el('div', { class: 'row' }, manage));

    async function load() {
        try {
            let a = await api.thisServerAccount();
            if (!a?.pseudo) {
                // Account of an app that keeps its key: the sign-in account says who.
                const page = await fetch('/web/etat').then((r) => r.json()).catch(() => ({}));
                a = { ...(page.compte ?? {}), mode: a?.mode ?? page.mode, created_at: a?.created_at };
            }
            pseudo.textContent = a.pseudo ?? '—';
            fingerprint.textContent = a.fingerprint ?? '—';
            const standalone = a.mode === 'autonome';
            mode.textContent = t(standalone ? 'web.mode.standalone' : 'web.mode.linked');
            since.textContent = a.created_at ? formatDate(a.created_at) : '—';
            note.textContent = t(standalone ? 'web.self.standaloneNote' : 'web.self.linkedNote');
        } catch (err) {
            note.textContent = errorMessage(err);
        }
    }
    return { root, load };
}

/** Builds the section; returns nothing when it is not on the page. */
export function initThisServer() {
    const section = document.getElementById(PAGE);
    if (!section) return;
    let state = null;
    let stateError = null;
    let timer = null;
    let visible = false;
    let tab = storedTab();

    const overview = relayOverview({ onTab: (k) => selectTab(k) });
    const settings = relayConfigForm({ onApplied: () => setTimeout(refresh, 5000), onDirty: (n) => showDirty(n) });
    const updates = relayUpdates({ onChanged: () => refresh() });
    const alerts = relayAlerts({ intro: 'web.self.alertsIntro' });
    const webPage = relayWebPage({ onChanged: () => setTimeout(refresh, 5000), withAccount: false });
    const torznab = relayTorznab();
    const hook = webhookCard();
    const account = accountCard();
    const link = linkCard();

    const logText = el('pre', { class: 'srv-journal', dataset: { moving: '' } });
    const logButton = el('button', { class: 'btn btn--ghost btn--sm', type: 'button' }, icon('refresh', 'icon--sm'), el('span', { text: t('srv.refresh') }));
    logButton.addEventListener('click', loadLog);
    const errorNote = el('p', { class: 'alert alert--warning', hidden: true });

    const panels = {
        vue: el('div', { class: 'srv-panel' }, overview.root),
        partage: el('div', { class: 'srv-panel srv-grid' },
            card('layers', t('srv.keepTitle'), t('srv.keepLead'), settings.parts.garde),
            card('cat-document', t('srv.sources'), t('srv.sourcesLead'), settings.parts.sources),
            el('section', { class: 'srv-card srv-card--wide', hidden: true, dataset: { shares: '' } }, settings.parts.dossiers),
            el('section', { class: 'srv-card srv-card--wide' },
                el('div', { class: 'srv-card__head' },
                    el('h3', { class: 'srv-card__title' }, icon('network', 'icon--sm'), el('span', { text: t('srv.ports') }))),
                el('p', { class: 'srv-card__lead', text: t('srv.portsLead') }),
                el('div', { class: 'srv-ports' }, settings.parts.ports))),
        ressources: el('div', { class: 'srv-panel srv-grid srv-grid--stack' },
            card('gauge', t('srv.res.title'), '', settings.parts.ressources),
            el('section', { class: 'srv-card' }, settings.parts.veille)),
        acces: el('div', { class: 'srv-panel srv-grid' }, wrap(webPage.root), wrap(torznab.root)),
        maj: el('div', { class: 'srv-panel srv-grid srv-grid--wide' },
            wrap(updates.root),
            card('settings', t('srv.update.how'), '', settings.parts.maj)),
        securite: el('div', { class: 'srv-panel srv-grid' }, wrap(alerts.root), hook.root),
        compte: el('div', { class: 'srv-panel srv-grid' }, account.root, link.root),
        journal: el('div', { class: 'srv-panel' },
            el('section', { class: 'srv-card' },
                el('div', { class: 'srv-card__head' },
                    el('h3', { class: 'srv-card__title' }, icon('cat-logiciel', 'icon--sm'), el('span', { text: t('srv.log') })),
                    logButton),
                logText)),
    };
    const sharesCard = panels.partage.querySelector('[data-shares]');

    const tabButtons = Object.fromEntries(TABS.map(([k, iconName, label]) => [k, el('button', {
        class: 'srv-tab', type: 'button', role: 'tab', dataset: { tab: k },
    }, icon(iconName, 'icon--sm'), el('span', { text: t(label) }))]));
    for (const [k, b] of Object.entries(tabButtons)) b.addEventListener('click', () => selectTab(k));

    const dirtyText = el('strong');
    const dirtyCancel = el('button', { class: 'btn btn--ghost btn--sm', type: 'button', text: t('srv.cancel') });
    const dirtyApply = el('button', { class: 'btn btn--primary btn--sm', type: 'button', text: t('web.self.apply') });
    const dirtyBar = el('div', { class: 'srv-applybar', hidden: true, role: 'status' },
        el('span', { class: 'srv-dot srv-dot--busy' }), dirtyText,
        el('span', { class: 'srv-applybar__help', text: t('web.self.applyHelp') }),
        el('span', { class: 'srv-applybar__space' }), dirtyCancel, dirtyApply);
    dirtyCancel.addEventListener('click', () => settings.reset());
    dirtyApply.addEventListener('click', () => settings.apply(dirtyApply));

    section.classList.add('srv-page');
    section.replaceChildren(
        el('div', { class: 'section__head' },
            el('h2', { class: 'section__title', text: t('web.self.title') }),
            el('p', { class: 'section__text', text: t('web.self.text') })),
        errorNote,
        el('div', { class: 'srv-pilot' }, el('div', { class: 'srv-tabbar', role: 'tablist' }, ...Object.values(tabButtons)), ...Object.values(panels)),
        dirtyBar);

    function showDirty(n) {
        dirtyBar.hidden = n === 0;
        dirtyText.textContent = t(n > 1 ? 'srv.changedMany' : 'srv.changedOne', { n });
    }

    function selectTab(k) {
        tab = k;
        try { localStorage.setItem(TAB_KEY, k); } catch { /* no storage */ }
        drawTabs();
        if (k === 'journal') loadLog();
        if (k === 'securite') hook.load();
        if (k === 'compte') account.load();
    }

    function drawTabs() {
        for (const [k, b] of Object.entries(tabButtons)) {
            b.setAttribute('aria-selected', String(k === tab));
            panels[k].hidden = k !== tab;
        }
    }

    async function loadLog() {
        setLoading(logButton, true);
        try {
            const { text } = await api.serverLog();
            logText.textContent = text.trim() || t('srv.logEmpty');
            logText.scrollTop = logText.scrollHeight;
        } catch (err) {
            logText.textContent = errorMessage(err);
        } finally {
            setLoading(logButton, false);
        }
    }

    function draw() {
        errorNote.hidden = !stateError;
        errorNote.textContent = stateError ?? '';
        if (state) {
            overview.show(state, self());
            settings.fill(state);
            sharesCard.hidden = !state.folders;
        }
        updates.show(state);
        alerts.show(state);
        webPage.show(state, self());
        torznab.show(state, self());
        drawTabs();
        showDirty(settings.changes());
    }

    async function refresh() {
        clearTimeout(timer);
        try {
            state = await api.serverState();
            stateError = null;
        } catch (err) {
            stateError = errorMessage(err);
        }
        draw();
        if (visible) timer = setTimeout(refresh, REFRESH_MS);
    }

    drawTabs();
    document.addEventListener('settings:shown', (event) => {
        visible = event.detail === PAGE;
        if (visible) {
            refresh();
            selectTab(tab);
        } else {
            clearTimeout(timer);
            link.stop();
        }
    });
}
