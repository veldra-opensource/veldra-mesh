/**
 * Settings > Account > Profile backup: encrypted export and restore
 * (also from the login screen, "Switching PCs?"). The
 * encryption and all the checks are done on the Rust side.
 * Since #236 the backup also carries the lists sorted on the network, can
 * run by itself every N days, and the key can be written as 24 words.
 */
import { api } from './api.js';
import { locale, t } from './i18n.js';
import { bindDialog, el, errorMessage, formatBytes, formatDate, icon, prefs, setLoading, toast } from './ui.js';

const MIN_PASSWORD = 10;
/** Same prefixes as `veldra_core::backup`: interface preferences. */
const DISPLAY_PREFIXES = ['veldra.', 'home.', 'boutique.'];

export function initBackup(onAuthenticated) {
    bindExport(document.querySelector('[data-form="backup-export"]'));
    const dialog = document.getElementById('backup-dialog');
    const open = bindRestore(dialog);
    document.querySelectorAll('[data-backup-open]').forEach((b) => b.addEventListener('click', open));
    const openPaper = bindPaperRestore(onAuthenticated);
    document.querySelectorAll('[data-paper-open]').forEach((b) => b.addEventListener('click', openPaper));
    const contents = document.querySelector('[data-backup-contents]');
    const auto = document.querySelector('[data-backup-auto]');
    const paper = document.querySelector('[data-paper-key]');
    if (!contents) return;
    bindPaperKey(paper);
    const refresh = () => {
        showContents(contents);
        showAuto(auto);
    };
    document.addEventListener('view:show', (event) => { if (event.detail === 'reglages') refresh(); });
}

/** Display preferences kept by the embedded browser. */
function displayPrefs() {
    const out = {};
    try {
        for (let i = 0; i < localStorage.length; i += 1) {
            const key = localStorage.key(i);
            if (DISPLAY_PREFIXES.some((p) => key.startsWith(p))) out[key] = localStorage.getItem(key);
        }
    } catch { /* storage unavailable: export the rest */ }
    return out;
}

function help(form, message, ok) {
    const node = form.querySelector('[data-help="backup"]');
    node.textContent = message;
    node.dataset.state = ok ? 'ok' : 'error';
}

function bindExport(form) {
    const { current, password, confirm } = form.elements;
    form.addEventListener('submit', async (event) => {
        event.preventDefault();
        const problem =
            (!current.value && t('set.currentMissing')) ||
            (password.value.length < MIN_PASSWORD && t('auth.passwordTooShort', { n: MIN_PASSWORD })) ||
            (password.value !== confirm.value && t('auth.passwordsDiffer'));
        if (problem) {
            help(form, problem, false);
            return;
        }
        const button = form.querySelector('[type="submit"]');
        setLoading(button, true);
        try {
            const path = await api.backupExport(current.value, password.value, displayPrefs());
            if (!path) return;
            form.reset();
            help(form, t('backup.exported', { path }), true);
            toast(t('backup.exportedShort'));
        } catch (err) {
            help(form, errorMessage(err), false);
        } finally {
            setLoading(button, false);
        }
    });
}

function bindRestore(dialog) {
    bindDialog(dialog);
    const form = dialog.querySelector('form');
    const fileLabel = dialog.querySelector('[data-backup-file]');
    const errorBox = form.querySelector('[data-form-error]');
    let path = null;

    const showError = (message) => {
        errorBox.textContent = message ?? '';
        errorBox.hidden = !message;
    };

    dialog.querySelector('[data-backup-pick]').addEventListener('click', async () => {
        try {
            const picked = await api.backupPick();
            if (picked) {
                path = picked;
                fileLabel.textContent = picked;
                fileLabel.hidden = false;
                showError(null);
            }
        } catch (err) {
            showError(errorMessage(err));
        }
    });

    form.addEventListener('submit', async (event) => {
        event.preventDefault();
        const els = form.elements;
        const parts = {
            account: els.account.checked,
            settings: els.settings.checked,
            secrets: els.secrets.checked,
            display: els.display.checked,
            lists: els.lists.checked,
        };
        const problem =
            (!path && t('backup.noFile')) ||
            (!els.password.value && t('backup.noPassword')) ||
            (!Object.values(parts).some(Boolean) && t('backup.nothing'));
        if (problem) {
            showError(problem);
            return;
        }
        const button = form.querySelector('[type="submit"]');
        setLoading(button, true);
        showError(null);
        try {
            const done = await api.backupRestore(path, els.password.value, parts);
            Object.entries(done.display ?? {}).forEach(([key, value]) => prefs.set(key, value));
            dialog.close();
            toast(done.pseudo ? t('backup.restoredAccount', { pseudo: done.pseudo }) : t('backup.restored'));
            // Everything is reread on reload: account, settings, display.
            setTimeout(() => window.location.reload(), 1500);
        } catch (err) {
            showError(errorMessage(err));
        } finally {
            setLoading(button, false);
        }
    });

    return () => {
        form.reset();
        path = null;
        fileLabel.textContent = '';
        fileLabel.hidden = true;
        showError(null);
        dialog.showModal();
    };
}

// --- What the backup carries (#236) ---

const nf = (n) => Number(n ?? 0).toLocaleString(locale());

function item(iconName, title, help, count, tone = '') {
    return el('div', { class: `bk-item${tone ? ` bk-item--${tone}` : ''}` }, icon(iconName, 'icon--sm'),
        el('div', {}, el('strong', { text: title }), el('small', { text: help })),
        count !== null && el('em', { text: count }));
}

async function showContents(box) {
    const c = await api.backupListsCounts().catch(() => null);
    if (!c) { box.hidden = true; return; }
    const later = prefs.getJson('veldra.plusTard', []).length;
    box.replaceChildren(
        el('h3', { class: 'section__group-title', text: t('bk.contentsTitle') }),
        el('div', { class: 'bk-items' },
            item('check-circle', t('bk.account'), t('bk.accountHelp'), null),
            item('check-circle', t('bk.settings'), t('bk.settingsHelp'), null),
            item('check-circle', t('bk.keys'), t('bk.keysHelp'), null),
            item('check-circle', t('bk.display'), t('bk.displayHelp'), later ? t('bk.laterCount', { n: nf(later) }) : null),
            item('check-circle', t('bk.blocked'), t('bk.blockedHelp'), nf(c.blocked), 'new'),
            item('check-circle', t('bk.masked'), t('bk.maskedHelp'), nf(c.masked), 'new'),
            item('check-circle', t('bk.follows'), t('bk.followsHelp'), `${nf(c.channels)} + ${nf(c.series)}`, 'new'),
            item('check-circle', t('bk.alerts'), t('bk.alertsHelp'), nf(c.alerts), 'new'),
            item('check-circle', t('bk.forum'), t('bk.forumHelp'), t('bk.forumCount', { words: nf(c.forum_words), lists: nf(c.forum_lists) }), 'new'),
            item('refresh', t('bk.network'), t('bk.networkHelp'), null, 'net'),
            item('block', t('bk.notIn'), t('bk.notInHelp'), null, 'net')));
    box.hidden = false;
}

// --- Automatic backup (#236) ---

const EVERY = [1, 7, 14, 30];
const KEEP = [2, 4, 8, 12];

function select(name, values, current, label, text) {
    return el('select', { class: 'input bk-select', name, 'aria-label': label },
        values.map((v) => new Option(text(v), String(v), false, v === current)));
}

async function showAuto(box) {
    let view;
    try {
        view = await api.backupAuto(displayPrefs());
    } catch {
        box.hidden = true;
        return;
    }
    const on = el('input', { class: 'setting__control', type: 'checkbox', name: 'enabled', ...(view.enabled ? { checked: '' } : {}) });
    const folder = el('input', { class: 'input', name: 'folder', value: view.folder ?? '', placeholder: t('bk.folderHint'), spellcheck: 'false' });
    const password = el('input', { class: 'input', name: 'password', type: 'password', autocomplete: 'new-password', placeholder: view.has_password ? t('bk.passwordKept') : '' });
    const confirm = el('input', { class: 'input', name: 'confirm', type: 'password', autocomplete: 'new-password' });
    const accountPassword = el('input', { class: 'input', name: 'account_password', type: 'password', autocomplete: 'current-password' });
    const helpLine = el('span', { class: 'field__help', 'data-help': 'auto' });
    const status = el('p', { class: 'bk-status' });
    const showStatus = (v) => {
        status.className = `bk-status${v.last_error ? ' bk-status--bad' : v.last_at ? ' bk-status--ok' : ''}`;
        const next = v.next_at ? formatDate(v.next_at) : null;
        status.replaceChildren(icon(v.last_error ? 'alert' : 'check-circle', 'icon--sm'), el('span', {
            text: v.last_error
                ? t('bk.lastError', { error: v.last_error })
                : v.last_at
                    ? t('bk.last', { date: formatDate(v.last_at), size: formatBytes(v.last_bytes), next: next ?? '—' })
                    : v.enabled ? t('bk.firstSoon') : t('bk.off'),
        }));
    };
    showStatus(view);
    const form = el('form', { class: 'bk-auto', novalidate: '' },
        el('label', { class: 'setting switch' },
            el('span', { class: 'setting__label', text: t('bk.autoSwitch') }),
            el('span', { class: 'setting__help', text: t('bk.autoHelp') }), on),
        el('div', { class: 'bk-row' },
            el('span', { text: t('bk.every') }), select('every_days', EVERY, view.every_days, t('bk.everyLabel'), (n) => t('bk.everyDays', { n })),
            el('span', { text: t('bk.in') }), folder,
            el('button', {
                class: 'btn btn--ghost', type: 'button',
                onclick: async () => { const p = await api.backupAutoPick().catch(() => null); if (p) folder.value = p; },
            }, t('bk.choose'))),
        el('div', { class: 'bk-row' },
            el('span', { text: t('bk.keep') }), select('keep', KEEP, view.keep, t('bk.keepLabel'), (n) => t('bk.keepN', { n })),
            el('span', { class: 'muted', text: t('bk.keepHint') })),
        el('div', { class: 'form form--inline' },
            el('label', { class: 'field' }, el('span', { class: 'field__label', text: t('bk.autoPassword') }), password),
            el('label', { class: 'field' }, el('span', { class: 'field__label', text: t('bk.confirm') }), confirm)),
        el('label', { class: 'field' },
            el('span', { class: 'field__label', text: t('bk.accountPassword') }), accountPassword,
            el('span', { class: 'field__help', text: t('bk.accountPasswordHelp') })),
        helpLine,
        status,
        el('div', { class: 'row' },
            el('button', { class: 'btn btn--primary', type: 'submit', text: t('bk.save') }),
            el('button', {
                class: 'btn btn--ghost', type: 'button',
                onclick: async (e) => {
                    const b = e.currentTarget;
                    setLoading(b, true);
                    try {
                        await api.backupAuto(displayPrefs());
                        const v = await api.backupAutoNow();
                        showStatus(v);
                        if (!v.last_error) toast(t('bk.doneNow'));
                    } catch (err) {
                        toast(errorMessage(err), 'error');
                    } finally {
                        setLoading(b, false);
                    }
                },
            }, t('bk.now'))));
    form.addEventListener('submit', async (event) => {
        event.preventDefault();
        if (password.value && password.value !== confirm.value) {
            helpLine.textContent = t('auth.passwordsDiffer');
            helpLine.dataset.state = 'error';
            return;
        }
        if (password.value && password.value.length < MIN_PASSWORD) {
            helpLine.textContent = t('auth.passwordTooShort', { n: MIN_PASSWORD });
            helpLine.dataset.state = 'error';
            return;
        }
        try {
            const v = await api.backupAutoSave({
                enabled: on.checked,
                every_days: Number(form.elements.every_days.value),
                folder: folder.value.trim() || null,
                keep: Number(form.elements.keep.value),
                password: password.value,
                account_password: accountPassword.value,
            });
            password.value = '';
            confirm.value = '';
            accountPassword.value = '';
            password.placeholder = v.has_password ? t('bk.passwordKept') : '';
            helpLine.textContent = t(v.enabled ? 'bk.savedOn' : 'bk.savedOff');
            helpLine.dataset.state = 'ok';
            showStatus(v);
        } catch (err) {
            helpLine.textContent = errorMessage(err);
            helpLine.dataset.state = 'error';
        }
    });
    box.replaceChildren(el('h3', { class: 'section__group-title' }, t('bk.autoTitle')), form);
    box.hidden = false;
}

// --- Paper key (#236) ---

function wordsGrid(words) {
    return el('ol', { class: 'bk-words' }, words.map((w) => el('li', { text: w })));
}

function bindPaperKey(box) {
    if (!box) return;
    const show = () => {
        const password = el('input', { class: 'input', type: 'password', autocomplete: 'current-password', 'aria-label': t('bk.currentPassword') });
        const result = el('div', { class: 'bk-paper__result' });
        const ask = el('form', { class: 'bk-paper__ask', novalidate: '' },
            el('label', { class: 'field' }, el('span', { class: 'field__label', text: t('bk.currentPassword') }), password),
            el('button', { class: 'btn btn--ghost', type: 'submit' }, icon('lock', 'icon--sm'), el('span', { text: t('paper.show') })));
        ask.addEventListener('submit', async (event) => {
            event.preventDefault();
            try {
                const words = await api.paperKey(password.value);
                password.value = '';
                result.replaceChildren(
                    el('p', { class: 'alert alert--warning', text: t('paper.warning') }),
                    wordsGrid(words),
                    el('button', { class: 'btn btn--ghost', type: 'button', onclick: () => result.replaceChildren() }, t('paper.hide')));
            } catch (err) {
                result.replaceChildren(el('p', { class: 'alert alert--danger', text: errorMessage(err) }));
            }
        });
        box.replaceChildren(
            el('h3', { class: 'section__group-title', text: t('paper.title') }),
            el('div', { class: 'bk-paper' },
                el('strong', { text: t('paper.lead') }),
                el('p', { class: 'muted', text: t('paper.text') }),
                ask, result));
        box.hidden = false;
    };
    show();
}

/** Login screen: "Recover my account with 24 words". */
function bindPaperRestore(onAuthenticated) {
    let dialog;
    return () => {
        if (!dialog) {
            const words = el('textarea', { class: 'input bk-words-input', name: 'words', rows: '4', spellcheck: 'false', autocomplete: 'off', placeholder: t('paper.wordsHint') });
            const pseudo = el('input', { class: 'input', name: 'pseudo', autocomplete: 'username', maxlength: '24' });
            const password = el('input', { class: 'input', name: 'password', type: 'password', autocomplete: 'new-password' });
            const confirm = el('input', { class: 'input', name: 'confirm', type: 'password', autocomplete: 'new-password' });
            const error = el('p', { class: 'alert alert--danger', hidden: true });
            const form = el('form', { class: 'form', novalidate: '' },
                el('div', { class: 'modal__head' },
                    el('h2', { class: 'modal__title', id: 'paper-title', text: t('paper.restoreTitle') }),
                    el('button', { class: 'icon-btn', type: 'button', 'data-close': '', title: t('common.close'), 'aria-label': t('common.close') }, icon('close'))),
                el('div', { class: 'modal__body form' },
                    el('p', { class: 'muted', text: t('paper.restoreText') }),
                    el('label', { class: 'field' }, el('span', { class: 'field__label', text: t('paper.words') }), words),
                    el('label', { class: 'field' }, el('span', { class: 'field__label', text: t('paper.pseudo') }), pseudo),
                    el('div', { class: 'form form--inline' },
                        el('label', { class: 'field' }, el('span', { class: 'field__label', text: t('paper.password') }), password),
                        el('label', { class: 'field' }, el('span', { class: 'field__label', text: t('bk.confirm') }), confirm)),
                    el('p', { class: 'muted', text: t('paper.listsNote') }),
                    error,
                    el('div', { class: 'row' },
                        el('button', { class: 'btn btn--ghost', type: 'button', 'data-close': '', text: t('common.cancel') }),
                        el('button', { class: 'btn btn--primary', type: 'submit', text: t('paper.restoreAction') }))));
            dialog = el('dialog', { class: 'modal', 'aria-labelledby': 'paper-title' }, form);
            document.body.append(dialog);
            bindDialog(dialog);
            form.addEventListener('submit', async (event) => {
                event.preventDefault();
                const problem =
                    (password.value.length < MIN_PASSWORD && t('auth.passwordTooShort', { n: MIN_PASSWORD })) ||
                    (password.value !== confirm.value && t('auth.passwordsDiffer')) ||
                    (!pseudo.value.trim() && t('paper.pseudoMissing'));
                error.hidden = !problem;
                error.textContent = problem || '';
                if (problem) return;
                const button = form.querySelector('[type="submit"]');
                setLoading(button, true);
                try {
                    const session = await api.paperKeyRestore(words.value, pseudo.value.trim(), password.value);
                    form.reset();
                    dialog.close();
                    toast(t('paper.restored', { pseudo: session.pseudo }));
                    onAuthenticated?.(session);
                } catch (err) {
                    error.hidden = false;
                    error.textContent = errorMessage(err);
                } finally {
                    setLoading(button, false);
                }
            });
        }
        dialog.showModal();
    };
}
