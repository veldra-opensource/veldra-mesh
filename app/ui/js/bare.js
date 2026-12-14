/**
 * Bare listings (#29): a listing with no description, no picture and no
 * details. A sharer without a good level who mostly sends bare listings gets
 * a warning, and everyone can say whether it is true for the listing they
 * open. The votes are signed with the reviews: they lower the sharer's trust
 * when they confirm, and remove the warning when they deny. Nobody rates a
 * person: the vote is about a listing.
 */
import { api } from './api.js';
import { locale, t } from './i18n.js';
import { el, errorMessage, icon, toast } from './ui.js';

async function pseudo() {
    const state = await api.authState().catch(() => ({}));
    return state.session?.pseudo ?? '';
}

const nf = (n) => Number(n ?? 0).toLocaleString(locale());

/**
 * Small warning chip: on cards, the sharer mostly sends bare listings; with
 * `one`, this listing itself is bare (profile).
 */
export function bareChip(one = false) {
    return el('span', { class: 'trust trust--warn bare-chip', title: t(one ? 'bare.oneTitle' : 'bare.chipTitle') },
        icon('alert', 'icon--sm'), el('span', { text: t(one ? 'bare.one' : 'bare.chip') }));
}

/** Warning and vote, in the sharer block of a listing. */
export function bareWarning(f) {
    const p = f.publisher_bare;
    if (!p?.warn && !f.bare) return null;
    const votes = { yes: 0, no: 0, mine: null };
    const box = el('div', { class: 'bare-warning' });
    if (f.bare) {
        api.listingBareVotes(f.id).then((v) => { Object.assign(votes, v); render(); }).catch(() => {});
    }
    const render = () => {
        box.replaceChildren(
            p?.warn ? el('p', { class: 'bare-warning__head' },
                icon('alert', 'icon--sm'),
                el('span', {},
                    el('strong', { text: t('bare.warnTitle') }),
                    ' ',
                    t('bare.warnText', { bare: nf(p.bare), listings: nf(p.listings) }))) : null,
            f.bare ? el('div', { class: 'bare-vote' },
                el('span', { class: 'bare-vote__q', text: t('bare.question') }),
                el('div', { class: 'bare-vote__buttons' },
                    voteButton(true, votes), voteButton(false, votes)),
                (votes.yes > 0 || votes.no > 0) && el('span', { class: 'bare-vote__count',
                    text: t('bare.counts', { yes: nf(votes.yes), no: nf(votes.no) }) })) : null,
            f.bare ? el('p', { class: 'bare-vote__note', text: t('bare.note') }) : null);
    };
    const voteButton = (value, v) => {
        const on = v.mine === value;
        return el('button', {
            type: 'button',
            class: `btn btn--sm ${on ? (value ? 'btn--danger' : 'btn--primary') : 'btn--ghost'}`,
            'aria-pressed': String(on),
            text: t(value ? 'bare.yes' : 'bare.no'),
            disabled: f.can_review === false,
            onclick: async () => {
                const next = on ? null : value;
                try {
                    Object.assign(votes, await api.listingBareVote(f.id, next, await pseudo()));
                    render();
                } catch (e) {
                    toast(errorMessage(e), 'error');
                }
            },
        });
    };
    render();
    return box;
}
