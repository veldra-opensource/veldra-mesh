/**
 * Temporary mute of a person (1 hour, 24 hours, 7 days or for good), in the
 * chat rooms, the private messages and/or the forum. Opened from the chat,
 * the private messages, the forum and Settings › Blocked and muted people.
 * Nothing is sent: it stays on this PC (see `service/src/messaging/mutes.rs`).
 */
import { api } from './api.js';
import { locale, t } from './i18n.js';
import { el, errorMessage, icon, setLoading, toast } from './ui.js';

const H = 3600;
/** Durations offered, in seconds (0: for good). */
export const DURATIONS = [['hour', H], ['day', 24 * H], ['week', 7 * 24 * H], ['ever', 0]];

const nowSecs = () => Math.floor(Date.now() / 1000);

/** "until tomorrow 22:35", "until 23 December"… for a duration. */
function untilText(secs) {
    if (!secs) return t('mute.everHelp');
    if (secs <= H) return t('mute.hourHelp');
    const end = new Date((nowSecs() + secs) * 1000);
    if (secs <= 24 * H) return t('mute.until', { when: end.toLocaleTimeString(locale(), { hour: '2-digit', minute: '2-digit' }) });
    return t('mute.untilDay', { when: end.toLocaleDateString(locale(), { day: 'numeric', month: 'long' }) });
}

/** What is left of a mute, in words. */
export function muteLeft(mute) {
    if (!mute.until) return t('mute.leftEver');
    const left = Math.max(0, mute.until - nowSecs());
    if (left < H) return t('mute.leftMin', { n: Math.max(1, Math.ceil(left / 60)) });
    if (left < 48 * H) return t('mute.leftHours', { n: Math.ceil(left / H) });
    return t('mute.leftDays', { n: Math.round(left / (24 * H)) });
}

/** Where a person is muted, as small tags. */
export function muteTags(mute) {
    return el('div', { class: 'fo-tags' }, ['chat', 'direct', 'forum'].filter((k) => mute[k])
        .map((k) => el('span', { text: t(`mute.where.${k}`) })));
}

/**
 * The window. `quote`: what made the user want to mute (optional).
 * `onDone(kind)`: after a mute ("mute") or a block ("block").
 */
export function openMuteDialog({ user, pseudo, quote = '', onDone = () => {} }) {
    let chosen = 24 * H;
    const where = { chat: true, direct: true, forum: true };
    const durations = el('div', { class: 'fo-reasons fo-reasons--4' }, DURATIONS.map(([k, secs]) => {
        const input = el('input', { type: 'radio', name: 'mute-for', value: k, checked: secs === chosen });
        const label = el('label', { class: `fo-opt${secs === chosen ? ' fo-opt--on' : ''}` }, input,
            el('span', {}, el('b', { text: t(`mute.for.${k}`) }), el('small', { text: untilText(secs) })));
        input.addEventListener('change', () => {
            chosen = secs;
            durations.querySelectorAll('.fo-opt').forEach((o) => o.classList.toggle('fo-opt--on', o === label));
            go.querySelector('span').textContent = t(`mute.go.${k}`);
        });
        return label;
    }));
    const toggle = (k) => {
        const input = el('input', { type: 'checkbox', checked: true });
        input.addEventListener('change', () => { where[k] = input.checked; });
        return el('label', { class: 'switch fo-switch' },
            el('span', {}, el('span', { text: t(`mute.on.${k}`) }), el('small', { class: 'muted', text: ` ${t(`mute.on.${k}Help`)}` })), input);
    };
    const go = el('button', { class: 'btn btn--primary', type: 'button' }, icon('clock', 'icon--sm'), el('span', { text: t('mute.go.day') }));
    const blockBtn = el('button', { class: 'btn btn--ghost fo-btn-no', type: 'button' }, icon('block', 'icon--sm'), el('span', { text: t('mute.blockInstead') }));
    const dialog = el('dialog', { class: 'modal fo-dialog modal--wide' },
        el('div', { class: 'modal__head' },
            el('h2', { class: 'modal__title', text: t('mute.title', { pseudo }) }),
            el('button', { class: 'icon-btn', type: 'button', 'aria-label': t('common.close'), title: t('common.close'), onclick: () => dialog.close() }, icon('close'))),
        el('div', { class: 'modal__body fo-modal__body' },
            quote ? el('div', { class: 'fo-quote' }, el('b', { text: pseudo }), el('span', { text: quote.slice(0, 280) })) : null,
            el('p', { class: 'fo-small', text: t('mute.howLong') }),
            durations,
            el('p', { class: 'fo-small', text: t('mute.where') }),
            toggle('chat'), toggle('direct'), toggle('forum'),
            el('div', { class: 'fo-cols' },
                el('div', { class: 'fo-box' }, el('h4', {}, icon('clock'), el('span', { text: t('mute.muteTitle') })), el('p', { text: t('mute.muteText', { pseudo }) })),
                el('div', { class: 'fo-box' }, el('h4', {}, icon('block'), el('span', { text: t('mute.blockTitle') })), el('p', { text: t('mute.blockText') })))),
        el('div', { class: 'fo-modal__foot' },
            el('button', { class: 'btn btn--ghost', type: 'button', onclick: () => dialog.close(), text: t('forum.cancel') }),
            blockBtn, go));
    go.addEventListener('click', async () => {
        if (!where.chat && !where.direct && !where.forum) { toast(t('mute.nowhere'), 'error'); return; }
        setLoading(go, true);
        try {
            await api.chatMute(user, pseudo, chosen ? nowSecs() + chosen : 0, where.chat, where.direct, where.forum);
            dialog.close();
            toast(chosen ? t('mute.done', { pseudo, left: untilText(chosen) }) : t('mute.doneEver', { pseudo }), 'success');
            onDone('mute');
        } catch (err) {
            toast(errorMessage(err), 'error');
            setLoading(go, false);
        }
    });
    blockBtn.addEventListener('click', async () => {
        setLoading(blockBtn, true);
        try {
            await api.chatHide(user, pseudo);
            dialog.close();
            toast(t('chat.hidden', { pseudo }));
            onDone('block');
        } catch (err) {
            toast(errorMessage(err), 'error');
            setLoading(blockBtn, false);
        }
    });
    dialog.addEventListener('click', (e) => { if (e.target === dialog) dialog.close(); });
    dialog.addEventListener('close', () => dialog.remove());
    document.body.append(dialog);
    dialog.showModal();
    return dialog;
}

/** A mute, one day longer (from its end, or from now if it has none). */
export async function extendMute(mute) {
    const base = Math.max(mute.until || 0, nowSecs());
    return api.chatMute(mute.user, mute.pseudo, base + 24 * H, mute.chat, mute.direct, mute.forum);
}
