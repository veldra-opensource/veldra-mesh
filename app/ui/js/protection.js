/**
 * Protection against viruses (issue #212): what the interface shows of
 * the checks made by the service (`service/src/protection.rs`).
 *
 * - On a listing: the "File safety" card, with the six layers (known
 *   fingerprints, local antivirus, signature, trap hints, sharer, age).
 * - In Downloads: the steps of the check before a download is marked
 *   ready, and the threat found, if any.
 * - In Settings › Protection: the switches, the personal VirusTotal and
 *   abuse.ch keys, and the antivirus found on this PC.
 *
 * Only fingerprints leave the PC, never a file. VirusTotal and abuse.ch
 * keys are the user's own: Veldra Mesh ships none.
 */
import { api } from './api.js';
import { keyBlock } from './apikeys.js';
import { t } from './i18n.js';
import { el, errorMessage, icon } from './ui.js';

const DAY = 86400;
const TRAP_CODES = ['double_extension', 'raccourci', 'programme_inattendu', 'programme_minuscule', 'archive_mot_de_passe', 'archive_chiffree'];
/** Categories where the card is always shown. */
const PROGRAM_CATEGORIES = ['logiciel', 'jeu'];

let options = { new_warning_days: 7 };
let optionsAsked = false;
function loadOptions() {
    if (optionsAsked) return;
    optionsAsked = true;
    api.settings().then((s) => { options = { ...options, ...s.protection }; }).catch(() => {});
}
document.addEventListener('settings:changed', (event) => { options = { ...options, ...event.detail.protection }; });

const fileName = (path) => String(path ?? '').split(/[\\/]/).pop();

/** Verdict pill: "verifie", "prudence", "menace" or unchecked. */
export function verdictPill(verdict, { small = false } = {}) {
    const look = {
        verifie: ['ok', 'check-circle'],
        prudence: ['warn', 'alert'],
        menace: ['bad', 'block'],
    }[verdict] ?? ['muted', 'shield'];
    return el('span', { class: `av-pill av-pill--${look[0]}${small ? ' av-pill--small' : ''}` },
        icon(look[1], 'icon--sm'), t(`av.verdict.${verdict ?? 'aucun'}`));
}

/** Text of a trap hint. */
export function trapText(trap) {
    const code = TRAP_CODES.includes(trap.code) ? trap.code : 'autre';
    return t(`av.trap.${code}`, { file: fileName(trap.file), detail: fileName(trap.detail ?? '') || trap.detail || '' });
}

/** Summary of the fingerprints of a finished check. */
function fingerprintLine(check) {
    const files = check.files.filter((f) => f.sha256);
    if (!files.length) return { tone: 'muted', text: t('av.fp.none') };
    const bad = files.find((f) => [f.virustotal, f.malwarebazaar, f.known].some((a) => a?.state === 'connu' && a.bad));
    if (bad) {
        const vt = bad.virustotal?.state === 'connu' && bad.virustotal.bad ? bad.virustotal : null;
        const mb = bad.malwarebazaar?.state === 'connu' ? bad.malwarebazaar : null;
        const parts = [
            vt && t('av.fp.vtBad', { n: vt.malicious, of: vt.engines }),
            mb && t('av.fp.mbBad', { name: mb.label || t('av.fp.malware') }),
        ].filter(Boolean);
        return { tone: 'bad', text: `${fileName(bad.path)} : ${parts.join(' · ') || t('av.fp.listedBad')}` };
    }
    const known = files.filter((f) => f.virustotal?.state === 'connu' || f.known?.state === 'connu');
    const noKey = files.some((f) => f.virustotal?.state === 'sans_cle');
    const engines = Math.max(0, ...known.map((f) => f.virustotal?.engines ?? 0));
    const flagged = Math.max(0, ...known.map((f) => f.virustotal?.malicious ?? 0));
    if (known.length === files.length && check.more_files === 0) {
        return {
            tone: flagged ? 'warn' : 'ok',
            text: engines ? t('av.fp.vtClean', { n: flagged, of: engines }) : t('av.fp.knownSoftware'),
        };
    }
    const unknown = files.length - known.length + (check.more_files || 0);
    return {
        tone: 'warn',
        text: [t('av.fp.unknown', { n: unknown }), noKey && t('av.fp.noKey')].filter(Boolean).join(' '),
    };
}

function signatureLine(check) {
    const signed = check.files.filter((f) => f.signature);
    if (!signed.length) return { tone: 'muted', text: t('av.sig.none') };
    const invalid = signed.find((f) => f.signature.state === 'invalide');
    if (invalid) return { tone: 'bad', text: t('av.sig.invalid', { file: fileName(invalid.path) }) };
    const unsigned = signed.find((f) => f.signature.state === 'non_signe');
    const good = signed.find((f) => f.signature.state === 'signe');
    if (unsigned) return { tone: 'warn', text: t('av.sig.unsigned', { file: fileName(unsigned.path) }) };
    if (good) return { tone: 'ok', text: t('av.sig.signed', { file: fileName(good.path), by: good.signature.by }) };
    if (signed.some((f) => f.signature.state === 'signe_non_verifie')) return { tone: 'ok', text: t('av.sig.present') };
    return { tone: 'muted', text: t('av.sig.unknown') };
}

function antivirusLine(check) {
    const av = check.antivirus;
    if (!av) return { tone: 'muted', text: t('av.local.pending') };
    if (av.skipped) return { tone: 'muted', text: t(`av.local.${av.skipped === 'desactive' ? 'off' : 'absent'}`) };
    const engine = t(`av.engine.${av.engine}`);
    const o = av.outcome ?? {};
    if (o.state === 'menace') return { tone: 'bad', text: t('av.local.threat', { engine, name: o.name, file: fileName(o.file) || '?' }) };
    if (o.state === 'erreur') return { tone: 'warn', text: t('av.local.error', { engine }) };
    return { tone: 'ok', text: t('av.local.clean', { engine }) };
}

function trapsLine(traps) {
    if (!traps) return { tone: 'muted', text: t('av.trap.pending') };
    if (!traps.length) return { tone: 'ok', text: t('av.trap.none') };
    return { tone: 'bad', node: el('ul', { class: 'av-list' }, traps.map((trap) => el('li', { text: trapText(trap) }))) };
}

/** Age of the listing and number of sources. */
function ageLine(f) {
    if (!f.published_at) return { tone: 'muted', text: t('av.age.unknown') };
    const days = Math.max(0, Math.floor((Date.now() / 1000 - f.published_at) / DAY));
    const peers = f.health?.peers;
    const since = days < 1 ? t('av.age.today') : days < 60 ? t('av.age.days', { n: days }) : t('av.age.months', { n: Math.floor(days / 30) });
    const text = [since, Number.isFinite(peers) && t('av.age.peers', { n: peers })].filter(Boolean).join(', ');
    const fresh = days < (options.new_warning_days ?? 7);
    return { tone: fresh ? 'warn' : 'ok', text: fresh ? `${text}. ${t('av.age.fresh')}` : text };
}

/** Reputation levels the service sends (catalogue/reputation.rs). */
const RANKS = ['tres_fiable', 'fiable', 'neutre', 'nouveau', 'douteux', 'pieges'];

function sharerLine(f, onSharer) {
    const rank = f.reputation?.rank ?? f.publisher_rank;
    const label = RANKS.includes(rank) ? t(`av.rank.${rank}`) : t('av.rank.none');
    const tone = { tres_fiable: 'ok', fiable: 'ok', douteux: 'warn', pieges: 'bad' }[rank] ?? 'muted';
    return {
        tone,
        node: el('span', {}, label, ' · ',
            el('button', { class: 'av-link', type: 'button', text: t('av.rank.see'), onclick: onSharer })),
    };
}

const TONE_ICON = { ok: 'check-circle', warn: 'alert', bad: 'block', muted: 'clock' };

function rowOf(label, line) {
    return el('li', { class: 'av-row' },
        icon(TONE_ICON[line.tone], `av-tone--${line.tone}`),
        el('b', { text: label }),
        line.node ?? el('span', { class: line.tone === 'muted' ? 'muted' : '', text: line.text }));
}

/** Overall verdict while the download is not checked yet. */
function guess(traps) {
    if (traps?.some((tr) => tr.code !== 'programme_inattendu')) return 'prudence';
    return null;
}

/**
 * "File safety" card of a listing. `exe` is the "Check the files" result
 * (traps), filled later; the check of the download, if any, comes from
 * the downloads list.
 */
export function listingSafety(f, { onSharer }) {
    loadOptions();
    const card = el('section', { class: 'fb-card av-card' });
    const pill = el('span', { class: 'av-head__pill' });
    const state = { contents: null, check: null };
    card.hidden = !PROGRAM_CATEGORIES.includes(f.category);

    const render = () => {
        const check = state.check?.state === 'fini' && state.check.files.length ? state.check : null;
        const running = state.check?.state === 'analyse';
        const traps = check?.traps ?? state.contents?.traps ?? null;
        const verdict = check?.verdict ?? guess(traps);
        const programs = Boolean(state.contents?.total) || Boolean(check);
        if (programs) card.hidden = false;
        card.className = `fb-card av-card${verdict ? ` av-card--${verdict}` : ''}`;
        pill.replaceChildren(verdictPill(running ? 'analyse' : verdict));
        const after = { tone: 'muted', text: running ? t('av.running') : t('av.afterDownload') };
        card.replaceChildren(...[
            el('div', { class: 'av-head' }, el('h4', { class: 'fb-card__title' }, icon('shield', 'icon--sm'), t('av.title')), pill),
            verdict === 'menace' && el('p', { class: 'alert alert--danger av-alert', text: t('av.blockedListing') }),
            el('ul', { class: 'av-rows' },
                rowOf(t('av.layer.fingerprints'), check ? fingerprintLine(check) : after),
                rowOf(t('av.layer.signature'), check ? signatureLine(check) : after),
                rowOf(t('av.layer.traps'), trapsLine(traps)),
                rowOf(t('av.layer.age'), ageLine(f)),
                rowOf(t('av.layer.sharer'), sharerLine(f, onSharer)),
                rowOf(t('av.layer.local'), check ? antivirusLine(check) : after)),
            el('p', { class: 'av-foot', text: t('av.privacy') })].filter(Boolean));
    };

    const hash = /xt=urn:btih:([0-9a-f]{40})/i.exec(f.magnet ?? '')?.[1]?.toLowerCase();
    if (hash) {
        api.torrents().then((items) => {
            const check = items.find((i) => i.id === hash)?.protection;
            if (check) { state.check = check; render(); }
        }).catch(() => {});
    }
    render();
    return {
        card,
        /** Result of "Check the files". */
        contents(r) { state.contents = r; render(); },
    };
}

/** Is this download blocked from opening (check running or threat)? */
export function blocksOpening(item) {
    const p = item.protection;
    return Boolean(p && p.files?.length && (p.state === 'analyse' || p.verdict === 'menace'));
}

/** Badge of a download while it is checked, or once a virus is found. */
export function downloadBadge(item) {
    const p = item.protection;
    if (!p || !p.files?.length) return null;
    if (p.state === 'analyse') return el('span', { class: 'badge badge--warning', text: t('av.badge.analyse') });
    if (p.verdict === 'menace') return el('span', { class: 'badge av-badge--bad', text: t('av.badge.menace') });
    if (p.verdict === 'verifie') return el('span', { class: 'badge av-badge--ok', text: t('av.badge.verifie') });
    return null;
}

/** Box of a download: steps of the check, or the threat found. */
export function downloadSafety(item, { onRemove }) {
    const p = item.protection;
    if (!p || !p.files?.length) return null;
    const step = (tone, text) => el('li', { class: `av-c-${tone}` }, icon(TONE_ICON[tone], 'icon--sm'), text);
    if (p.state === 'analyse') {
        const steps = ['empreintes', 'antivirus', 'signature', 'pieges'];
        const at = steps.indexOf(p.step);
        return el('div', { class: 'av-box alert--info', role: 'status' },
            el('strong', {}, icon('shield', 'icon--sm'), t('av.dl.checking')),
            el('ul', { class: 'av-steps' }, steps.map((s, n) => step(n < at ? 'ok' : 'muted',
                n === at ? t(`av.dl.step.${s}Running`, { done: p.done, total: p.total }) : t(`av.dl.step.${s}`)))),
            el('progress', { class: 'progress', max: String(Math.max(1, p.total)), value: String(p.done) }));
    }
    const lines = [fingerprintLine(p), antivirusLine(p), signatureLine(p)];
    const traps = p.traps ?? [];
    const summary = el('ul', { class: 'av-steps' },
        lines.filter((l) => l.tone !== 'muted').map((l) => step(l.tone, l.text)),
        traps.map((trap) => step('warn', trapText(trap))),
        !traps.length && step('ok', t('av.trap.none')));
    if (p.verdict === 'menace') {
        return el('div', { class: 'av-box alert--danger', role: 'alert' },
            el('strong', {}, icon('block', 'icon--sm'), t('av.dl.threat')),
            el('p', { text: p.paused ? t('av.dl.threatPaused') : t('av.dl.threatNotOpen') }),
            summary,
            el('div', { class: 'av-actions' },
                el('button', { class: 'btn btn--ghost btn--sm', type: 'button', onclick: onRemove }, icon('trash', 'icon--sm'), t('av.dl.remove'))));
    }
    const ok = p.verdict === 'verifie';
    return el('div', { class: `av-box ${ok ? 'alert--success' : 'alert--warning'}`, role: 'status' },
        el('strong', {}, icon(ok ? 'check-circle' : 'alert', 'icon--sm'), t(ok ? 'av.dl.verified' : 'av.dl.caution')),
        summary);
}

/** Settings › Protection. `save(patch)` saves the settings. */
export function initProtectionSettings(section, save) {
    const keys = section.querySelector('[data-av-keys]');
    const engine = section.querySelector('[data-av-engine]');
    const reload = () => renderKeys();
    async function renderKeys() {
        try {
            const states = await api.apiKeys();
            const hint = new Map(states.map((s) => [s.id, s.hint]));
            keys.replaceChildren(
                keyBlock({ id: 'virustotal', site: 'virustotal.com/gui/my-apikey', provider: 'virustotal', helper: false }, hint.get('virustotal'), reload),
                keyBlock({ id: 'abusech', site: 'auth.abuse.ch', provider: 'abusech', helper: false }, hint.get('abusech'), reload));
        } catch (err) {
            keys.replaceChildren(el('p', { class: 'alert alert--danger', text: errorMessage(err) }));
        }
    }
    async function renderEngine() {
        try {
            const s = await api.protectionStatus();
            engine.replaceChildren(s.antivirus
                ? el('span', { class: 'av-pill av-pill--ok' }, icon('check-circle', 'icon--sm'), t('av.set.found', { engine: t(`av.engine.${s.antivirus}`) }))
                : el('span', { class: 'av-pill av-pill--warn' }, icon('alert', 'icon--sm'), t(s.system === 'windows' ? 'av.set.noDefender' : 'av.set.noClamav')));
        } catch {
            engine.replaceChildren();
        }
    }
    let saved = {};
    for (const box of section.querySelectorAll('[data-av-option]')) {
        box.addEventListener('change', () => {
            const value = box.type === 'checkbox' ? box.checked : Number(box.value);
            save({ protection: { ...saved, [box.dataset.avOption]: value } });
        });
    }
    renderKeys();
    renderEngine();
    return {
        fill(settings) {
            const p = settings.protection ?? {};
            saved = p;
            for (const box of section.querySelectorAll('[data-av-option]')) {
                const value = p[box.dataset.avOption];
                if (box.type === 'checkbox') box.checked = value !== false;
                else if (value !== undefined) box.value = String(value);
            }
        },
    };
}
