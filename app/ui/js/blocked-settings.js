/**
 * Settings › Blocked and muted people: one place for the chat, the private
 * messages and the forum. Mutes end on their own; a block lasts until it is
 * lifted (lifting it also withdraws the public block on the forum, if the
 * user had sent one).
 *
 * On the server web page the forum's public block cannot be signed yet: a
 * block made there stays on the server (as from the chat), and a public one
 * is lifted from the app.
 */
import { api, WEB } from './api.js';
import { t } from './i18n.js';
import { extendMute, muteLeft, muteTags, openMuteDialog } from './mute.js';
import { fingerprint } from './talk.js';
import { el, errorMessage, formatDate, icon, toast } from './ui.js';

const avatar = (pseudo) => el('span', { class: 'avatar', 'aria-hidden': 'true', text: (pseudo || '?').slice(0, 1).toUpperCase() });

export function bindBlockedSettings(container) {
    if (!container) return { refresh() {} };

    async function act(work, done) {
        try {
            await work();
            if (done) toast(done, 'success');
        } catch (err) {
            toast(errorMessage(err), 'error');
        }
        refresh();
    }

    /** A person typed as a username or a fingerprint, among those known here. */
    async function find(text, known) {
        const v = text.trim();
        if (/^[0-9a-f]{64}$/i.test(v)) return { user: v.toLowerCase(), pseudo: known.find((p) => p.user === v.toLowerCase())?.pseudo ?? fingerprint(v) };
        const people = [...known, ...(await api.messagingPeople().catch(() => []))];
        const low = v.toLowerCase().replace(/^.*·/, '');
        const hits = new Map();
        for (const p of people) {
            if (p.pseudo?.toLowerCase() === low || fingerprint(p.user).toLowerCase() === low) hits.set(p.user, p);
        }
        if (hits.size === 1) return [...hits.values()][0];
        throw new Error(hits.size ? t('blocked.ambiguous') : t('blocked.notFound'));
    }

    async function refresh() {
        let mutes;
        let hidden;
        let moderation;
        try {
            [mutes, hidden, moderation] = await Promise.all([api.chatMutes(), api.chatHidden(), api.forumModeration().catch(() => ({ blocked: [] }))]);
        } catch {
            return; // service unavailable: the lists stay as they are
        }
        const forumOf = new Map((moderation.blocked ?? []).map((b) => [b.key, b]));
        const muteRows = mutes.length
            ? el('div', { class: 'fo-rows' }, mutes.map((m) => el('div', { class: 'fo-row' }, avatar(m.pseudo),
                el('div', { class: 'grow' }, el('span', { text: m.pseudo || fingerprint(m.user) }), el('small', { text: muteLeft(m) })),
                muteTags(m),
                m.until ? el('button', { class: 'btn btn--ghost btn--sm', type: 'button', text: t('mute.plusDay'),
                    onclick: () => act(() => extendMute(m), t('mute.extended', { pseudo: m.pseudo })) }) : null,
                el('button', { class: 'btn btn--ghost btn--sm', type: 'button', text: t('mute.lift'),
                    onclick: () => act(() => api.chatUnmute(m.user), t('mute.lifted', { pseudo: m.pseudo })) }))))
            : el('p', { class: 'field__help', text: t('mute.none') });
        const blockRows = hidden.length
            ? el('div', { class: 'fo-rows' }, hidden.map((h) => {
                const f = forumOf.get(h.user);
                const sub = [t('blocked.since', { date: formatDate(h.at) }), f?.posts ? t('forum.mod.posts', { n: f.posts }) : null].filter(Boolean).join(' · ');
                return el('div', { class: 'fo-row' }, avatar(h.pseudo),
                    el('div', { class: 'grow' }, el('span', { text: h.pseudo || fingerprint(h.user) }), el('small', { text: sub })),
                    el('div', { class: 'fo-tags' }, ['chat', 'direct', 'forum'].map((k) => el('span', { text: t(`mute.where.${k}`) })),
                        f?.public ? el('span', { class: 'fo-tags__public', text: t('blocked.public') }) : null),
                    WEB && f?.public ? null : el('button', { class: 'btn btn--ghost btn--sm', type: 'button', text: t('forum.mod.unblock'),
                        onclick: () => act(() => (WEB ? api.chatUnhide(h.user) : api.forumBlock(h.user, h.pseudo, false)), t('forum.unblocked', { pseudo: h.pseudo })) }));
            }))
            : el('p', { class: 'field__help', text: t('forum.mod.noPeople') });
        const input = el('input', { class: 'input', placeholder: t('blocked.addPlaceholder'), 'aria-label': t('blocked.add') });
        const known = [...mutes, ...hidden].map((p) => ({ user: p.user, pseudo: p.pseudo }));
        const pick = async (then) => {
            try {
                const person = await find(input.value, known);
                then(person);
            } catch (err) {
                toast(errorMessage(err), 'error');
            }
        };
        const muteBtn = el('button', { class: 'btn btn--ghost', type: 'button', onclick: () => pick((p) => openMuteDialog({ ...p, onDone: refresh })) },
            icon('clock', 'icon--sm'), el('span', { text: t('blocked.mute') }));
        const blockBtn = el('button', { class: 'btn btn--ghost fo-btn-no', type: 'button', onclick: () => pick((p) => act(() => api.chatHide(p.user, p.pseudo), t('chat.hidden', { pseudo: p.pseudo }))) },
            icon('block', 'icon--sm'), el('span', { text: t('blocked.block') }));
        const title = (ic, text, n) => el('h3', { class: 'section__group-title fo-group-title' }, icon(ic, 'icon--sm'), el('span', { text }), el('span', { class: 'badge badge--muted', text: String(n) }));
        container.replaceChildren(
            el('div', { class: 'section__group' }, title('clock', t('blocked.muted'), mutes.length), muteRows),
            el('div', { class: 'section__group' }, title('block', t('blocked.blocked'), hidden.length), blockRows),
            el('div', { class: 'section__group' }, el('h3', { class: 'section__group-title', text: t('blocked.add') }),
                el('div', { class: 'fo-add' }, input, muteBtn, blockBtn),
                el('div', { class: 'fo-info' }, icon('info'), el('span', { text: t('blocked.note') }))));
    }

    return { refresh };
}
