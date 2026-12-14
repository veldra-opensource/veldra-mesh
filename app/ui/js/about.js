/**
 * Settings › About, in the app and on a server's web page: versions (app
 * and service, linked server; on the web page the server and its
 * interface), update channel, build date, commit and system; a button to
 * look for an update; the project's links (source, notes of the installed
 * version, "Report a problem" with the User feedback form filled in,
 * roadmap, star, backup copy); the licence; and an "Info for a report"
 * block to copy, without any personal data (no username, path or address).
 */
import { api, WEB } from './api.js';
import { locale, t } from './i18n.js';
import { el, errorMessage, formatDate, icon, setLoading, toast } from './ui.js';

const PAGE = 's-apropos';
const REPO = 'https://github.com/veldra-opensource/veldra-mesh';
const LINKS = {
    source: REPO,
    roadmap: 'https://github.com/users/Veldra-opensource/projects/1',
    star: `${REPO}/stargazers`,
    mirror: 'https://git.veldra.cc/veldra-opensource/veldra-mesh',
};

/** System for the feedback form (its "System" list). */
function systemChoice(info) {
    if (info.kind === 'linux' || (!info.kind && info.os === 'linux')) return 'Linux';
    if (info.kind) return 'Docker / NAS';
    if (info.os === 'macos') return 'macOS';
    return '';
}

const tag = (info) => (info.web && info.server_version ? `serveur-v${info.server_version}` : `v${info.version}`);

export function initAbout() {
    const section = document.getElementById(PAGE);
    if (!section) return;
    const rows = el('dl', { class: 'kv' });
    const report = el('pre', { class: 'about__report', dataset: { moving: '' } });
    const copy = el('button', { class: 'btn btn--ghost btn--sm', type: 'button' }, icon('copy', 'icon--sm'), el('span', { text: t('about.copy') }));
    const check = el('button', { class: 'btn btn--primary btn--sm', type: 'button' }, icon('refresh', 'icon--sm'), el('span', { text: t('about.check') }));
    const checkStatus = el('p', { class: 'field__help', role: 'status' });
    const links = el('div', { class: 'about__links' });
    section.replaceChildren(
        el('div', { class: 'section__head' },
            el('h2', { class: 'section__title', text: t('set.about') }),
            el('p', { class: 'section__text', text: t(WEB ? 'about.introWeb' : 'about.intro') })),
        rows,
        el('div', { class: 'section__group' }, el('div', { class: 'row' }, check), checkStatus),
        el('div', { class: 'section__group' },
            el('h3', { class: 'section__group-title', text: t('about.project') }),
            links),
        el('div', { class: 'section__group' },
            el('h3', { class: 'section__group-title', text: t('about.report') }),
            el('p', { class: 'field__help', text: t('about.reportHelp') }),
            report,
            el('div', { class: 'row' }, copy)));
    let info = null;

    const row = (key, value) => [el('dt', { text: t(key) }), el('dd', { class: 'break' }, value)];
    // Changes with every build: hidden in the interface check's screenshots.
    const moving = (key, value) => [el('dt', { text: t(key) }), el('dd', { class: 'break', dataset: { moving: '' } }, value)];
    const mono = (text) => el('code', { class: 'code', text });

    function open(url) {
        api.openProjectLink(url).catch((err) => toast(errorMessage(err), 'error'));
    }

    function linkButton(iconName, key, url) {
        const b = el('button', { class: 'btn btn--ghost btn--sm about__link', type: 'button' }, icon(iconName, 'icon--sm'), el('span', { text: t(key) }));
        b.addEventListener('click', () => open(url));
        return b;
    }

    function reportText() {
        const lines = [
            `Veldra Mesh ${info.web ? t('about.webPage') : t('about.app')}`,
            `${t('about.version')}: ${info.version}`,
            info.server_version ? `${t('about.serverVersion')}: ${info.server_version}` : null,
            info.linked ? `${t('about.linked')}: ${info.linked}` : null,
            `${t('about.channel')}: ${info.channel ?? '—'}`,
            `${t('about.built')}: ${info.build ? new Date(info.build * 1000).toISOString().slice(0, 10) : '—'}`,
            `${t('about.commit')}: ${info.commit || '—'}`,
            `${t('about.system')}: ${info.os ?? ''} ${info.arch ?? ''}${info.kind ? ` (${info.kind})` : ''}${info.portable ? ' (portable)' : ''}`.trim(),
            `${t('about.language')}: ${locale()}`,
        ];
        return lines.filter(Boolean).join('\n');
    }

    function issueUrl() {
        const params = new URLSearchParams({ template: 'retour-utilisateur.yml', version: `v${info.server_version && info.web ? info.server_version : info.version}`, journal: reportText() });
        const system = systemChoice(info);
        if (system) params.set('systeme', system);
        return `${REPO}/issues/new?${params}`;
    }

    function draw() {
        rows.replaceChildren(
            ...row('about.name', 'Veldra Mesh'),
            ...(info.web
                ? [...row('about.server', info.server_version || info.version), ...row('about.interface', info.version)]
                : [...row('about.version', info.version), ...row('about.service', info.service ?? '—'),
                    ...(info.linked ? row('about.linked', info.linked) : [])]),
            ...row('about.channel', info.channel ?? '—'),
            ...moving('about.built', info.build ? formatDate(info.build) : '—'),
            ...moving('about.commit', mono(info.commit || '—')),
            ...row('about.system', `${info.os ?? ''} · ${info.arch ?? ''}${info.kind ? ` · ${t(`srv.type.${info.kind}`)}` : ''}`),
            ...row('about.licence', t('about.licenceValue')),
            ...row('about.network', t('about.networkValue')));
        links.replaceChildren(
            linkButton('book', 'about.link.source', LINKS.source),
            linkButton('package', 'about.link.notes', `${REPO}/releases/tag/${tag(info)}`),
            linkButton('alert', 'about.link.report', issueUrl()),
            linkButton('calendar', 'about.link.roadmap', LINKS.roadmap),
            linkButton('star', 'about.link.star', LINKS.star),
            linkButton('cloud', 'about.link.mirror', LINKS.mirror));
        report.textContent = reportText();
    }

    async function load() {
        try {
            info = await api.aboutInfo();
        } catch {
            return;
        }
        const status = await api.updateStatus().catch(() => null);
        info.channel = status ? t(`update.src.${status.source ?? 'github'}`) : null;
        if (!WEB) {
            const net = await api.networkStatus().catch(() => null);
            info.service = net?.version ?? null;
            info.linked = await linkedServer();
        }
        draw();
    }

    copy.addEventListener('click', async () => {
        try {
            await navigator.clipboard.writeText(report.textContent);
            toast(t('about.copied'));
        } catch {
            // No clipboard (plain HTTP page): the text is selected instead.
            const range = document.createRange();
            range.selectNodeContents(report);
            getSelection().removeAllRanges();
            getSelection().addRange(range);
            toast(t('about.selected'));
        }
    });

    // The search runs in the service: its count of searches tells when it ends.
    check.addEventListener('click', async () => {
        setLoading(check, true);
        checkStatus.textContent = t('about.checking');
        delete checkStatus.dataset.state;
        try {
            const since = (await api.updateCheck())?.checks ?? 0;
            let s = null;
            for (let i = 0; i < 40; i += 1) {
                await new Promise((resolve) => { setTimeout(resolve, 1500); });
                s = await api.updateStatus().catch(() => null);
                if (s && !s.checking && s.checks > since) break;
            }
            if (s?.state === 'erreur' && s.via !== 'pair') throw s.message || t('update.failed');
            checkStatus.textContent = s?.pending ? t('about.found') : t('about.upToDate');
            checkStatus.dataset.state = 'ok';
        } catch (err) {
            checkStatus.textContent = errorMessage(err);
            checkStatus.dataset.state = 'error';
        } finally {
            setLoading(check, false);
        }
    });

    document.addEventListener('settings:shown', (event) => {
        if (event.detail === PAGE) load();
    });
}

/** Version of the server this app drives, if any. */
async function linkedServer() {
    try {
        const list = await api.serverConnections();
        if (!list?.active) return null;
        const state = await api.serverState();
        const m = state?.maj;
        return m?.serveur_version || m?.version || m?.commit || null;
    } catch {
        return null;
    }
}
