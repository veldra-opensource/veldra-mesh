/**
 * "Propose removal" on a catalogue listing. The vote is signed by the
 * user's sharing key and passes from Veldra to Veldra, like a review. One
 * voice changes nothing: the listing is masked for everyone once several
 * people agree (see `service/src/catalogue/removals.rs`). A masked listing
 * leaves the lists; only its exact torrent name or fingerprint finds it.
 *
 * Returns two parts that fill in on their own: `button`, at the very bottom
 * of the actions column, and `card`, at the top of the listing (shown once
 * someone asked for the removal). Both stay empty where votes are not
 * available (the server's web page).
 */
import { api } from './api.js';
import { t } from './i18n.js';
import { bindDialog, el, errorMessage, icon, toast } from './ui.js';

/** Reasons, as stored and sent over the network. */
export const REASONS = ['fake', 'malware', 'spam', 'illegal'];
/** "Keep" vote (#238), also sent over the network. */
export const KEEP = 'keep';

let reasonDialog;

/** Window that asks for the reason; resolves with it, or null if cancelled. */
function askReason(title) {
    if (!reasonDialog) {
        const head = el('h2', { class: 'modal__title', id: 'removal-title' });
        const form = el('form', { method: 'dialog', class: 'removal-form' });
        reasonDialog = el('dialog', { class: 'modal removal-dialog', 'aria-labelledby': 'removal-title' },
            el('div', { class: 'modal__head' }, head,
                el('button', { class: 'icon-btn', type: 'button', 'data-close': '', title: t('common.close'), 'aria-label': t('common.close') }, icon('close'))),
            form);
        document.body.append(reasonDialog);
        bindDialog(reasonDialog);
        reasonDialog.parts = { head, form };
    }
    const { head, form } = reasonDialog.parts;
    head.textContent = t('rem.dialogTitle', { title });
    const options = REASONS.map((r, i) => el('label', { class: 'removal-opt' },
        el('input', { type: 'radio', name: 'reason', value: r, ...(i === 0 ? { checked: '' } : {}) }),
        el('span', {}, el('strong', { text: t(`rem.reason.${r}`) }), el('small', { text: t(`rem.reason.${r}.help`) }))));
    const rule = (name, key) => el('li', {}, icon(name, 'icon--sm'), el('span', { text: t(key) }));
    form.replaceChildren(
        el('div', { class: 'modal__body' },
            el('p', { class: 'muted', text: t('rem.why') }),
            el('div', { class: 'removal-opts', role: 'radiogroup' }, options),
            el('ul', { class: 'removal-rules' },
                rule('users', 'rem.rule.voices'),
                rule('search', 'rem.rule.search'),
                rule('refresh', 'rem.rule.undo'))),
        el('div', { class: 'modal__foot' },
            el('button', { class: 'btn btn--ghost', type: 'button', 'data-close': '', text: t('common.cancel') }),
            el('button', { class: 'btn btn--danger', type: 'submit', value: 'ok' }, icon('trash', 'icon--sm'), el('span', { text: t('rem.propose') }))));
    form.querySelectorAll('[data-close]').forEach((b) => b.addEventListener('click', () => reasonDialog.close('')));
    return new Promise((resolve) => {
        reasonDialog.addEventListener('close', () => {
            const picked = form.querySelector('input[name=reason]:checked')?.value;
            resolve(reasonDialog.returnValue === 'ok' && picked ? picked : null);
        }, { once: true });
        reasonDialog.returnValue = '';
        reasonDialog.showModal();
    });
}

/** "2 of 3" as small bars. */
function meter(voters, needed) {
    const n = Math.max(voters, needed);
    return el('span', { class: 'removal-dots', 'aria-hidden': 'true' },
        Array.from({ length: n }, (_, i) => el('span', { class: i < voters ? 'on' : '' })));
}

export function listingRemoval(f) {
    const button = el('div', { class: 'removal-action' });
    const card = el('div', { class: 'removal-slot' });

    async function send(promise, done) {
        try {
            render(await promise);
            toast(t(done));
            document.dispatchEvent(new Event('catalogue:changed'));
        } catch (err) {
            toast(errorMessage(err), 'error');
            load();
        }
    }

    async function propose() {
        const reason = await askReason(f.title);
        if (reason) await send(api.listingRemovalVote(f.id, reason), 'rem.sent');
    }

    function renderButton(board) {
        if (!board.target || !board.can_vote) {
            button.replaceChildren();
            return;
        }
        const keeping = board.mine === KEEP;
        const mine = Boolean(board.mine) && !keeping;
        if (keeping) {
            button.replaceChildren(el('hr', { class: 'removal-sep' }), el('button', {
                class: 'btn btn--ghost btn--sm btn--block removal-btn removal-btn--keep', type: 'button', 'aria-pressed': 'true',
                onclick: (e) => { e.currentTarget.disabled = true; send(api.listingRemovalWithdraw(f.id), 'rem.keepWithdrawn'); },
            }, icon('check-circle', 'icon--sm'), el('span', { text: t('rem.keepMine') })),
            el('p', { class: 'removal-help', text: t('rem.keepMineHelp') }));
            return;
        }
        const b = el('button', {
            class: `btn btn--ghost btn--sm btn--block removal-btn${mine ? ' removal-btn--on' : ''}`,
            type: 'button', 'aria-pressed': String(mine),
            onclick: () => {
                b.disabled = true;
                if (mine) send(api.listingRemovalWithdraw(f.id), 'rem.withdrawn');
                else propose().finally(() => { b.disabled = false; });
            },
        }, icon(mine ? 'check-circle' : 'trash', 'icon--sm'), el('span', { text: t(mine ? 'rem.mine' : 'rem.propose') }));
        button.replaceChildren(el('hr', { class: 'removal-sep' }), b,
            el('p', { class: 'removal-help', text: t(mine ? 'rem.mineHelp' : 'rem.help') }));
    }

    function renderCard(board) {
        if (!board.voters && !board.removed) {
            card.replaceChildren();
            return;
        }
        const reasons = Object.entries(board.reasons ?? {})
            .sort((a, b) => b[1] - a[1])
            .map(([r, n]) => el('span', { text: t('rem.reasonCount', { reason: t(`rem.reason.${r}`), n }) }));
        const missing = Math.max(0, board.needed - board.voters);
        const status = board.removed
            ? t('rem.removedCount', { n: board.voters })
            : missing > 0
                ? t('rem.progress', { n: board.voters, needed: board.needed, missing })
                : t('rem.waitWeight', { n: board.voters });
        const confirm = !board.removed && board.can_vote && !board.mine && el('button', {
            class: 'btn btn--danger btn--sm', type: 'button',
            onclick: (e) => { e.currentTarget.disabled = true; propose().finally(() => load()); },
        }, icon('check-circle', 'icon--sm'), el('span', { text: t('rem.confirm') }));
        // "Keep" (#238): disagree with the removal; each voice cancels one.
        const keep = board.can_vote && !board.mine && el('button', {
            class: 'btn btn--ghost btn--sm', type: 'button', title: t('rem.keepHelp'),
            onclick: (e) => { e.currentTarget.disabled = true; send(api.listingRemovalVote(f.id, KEEP), 'rem.keepSent'); },
        }, icon('shield', 'icon--sm'), el('span', { text: t('rem.keep') }));
        const keepers = board.keepers > 0 && el('span', { class: 'removal-keepers' }, icon('check-circle', 'icon--sm'),
            el('span', { text: t('rem.keepers', { n: board.keepers }) }));
        card.replaceChildren(el('section', { class: `removal-card${board.removed ? ' removal-card--removed' : ''}`, role: 'status' },
            el('h4', {}, icon(board.removed ? 'block' : 'alert', 'icon--sm'),
                el('span', { text: board.removed ? t('rem.removedTitle') : t('rem.proposedTitle', { n: board.voters }) })),
            el('div', { class: 'removal-meter' }, meter(board.voters, board.needed), el('span', { text: status })),
            (reasons.length > 0 || keepers) && el('div', { class: 'removal-reasons' }, reasons, keepers),
            board.removed && el('p', { text: t('rem.removedText') }),
            (confirm || keep) && el('div', { class: 'removal-actions' }, confirm, keep),
            el('a', { class: 'removal-log-link', href: '#journal', text: t('rem.seeLog'), onclick: (e) => e.currentTarget.closest('dialog')?.close() }),
            !board.removed && el('small', { text: t('rem.signed') })));
    }

    function render(board) {
        renderButton(board);
        renderCard(board);
    }

    function load() {
        api.listingRemoval(f.id).then(render).catch(() => {
            // Not available here (server's web page) or service busy: nothing shown.
            button.replaceChildren();
            card.replaceChildren();
        });
    }
    load();
    return { button, card };
}
