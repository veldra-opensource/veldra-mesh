/**
 * Chat: the public room of the user's language. Everyone reads and
 * writes there; you can reply to a message and write privately to someone.
 * Messages travel encrypted between the participants' services.
 */
import { api } from './api.js';
import { openMuteDialog } from './mute.js';
import { t } from './i18n.js';
import { menuItem, openMenu, personHeader } from './person-menu.js';
import { bindComposer, personRow, renderMessages, runningPeople } from './talk.js';
import { levelsOf, openPublisherProfile } from './trust.js';
import { errorMessage, prefs, setText, toast } from './ui.js';

const POLL_MS = 2000;
const PEOPLE_MS = 10000;
/** People shown in the right panel; the rest is on the "On the network" page. */
const PANEL_MAX = 5;

export function initChat({ onWriteTo }) {
    const view = document.querySelector('[data-view="chat"]');
    const list = view.querySelector('[data-chat-list]');
    const badge = document.querySelector('[data-chat-badge]');
    let me = '';
    let room = '';
    let messages = [];
    let timer = null;
    let peopleTimer = null;
    let visible = false;
    /** People online (all rooms), for a username's card. */
    let online = [];
    /** Everyone known (online or not): user → sharing key of their listings. */
    const publisherOf = new Map();
    /** user → trust level of their listings (#29). */
    let trust = {};
    // Chat turned off (setting of this PC): no badge or visible room, but
    // messages keep arriving and are all there when it is turned back on.
    const OFF_KEY = 'veldra.chat.coupe';
    const item = document.querySelector('[data-chat-item]');
    const toggle = document.querySelector('[data-chat-toggle]');
    const offCard = view.querySelector('[data-chat-off]');
    const isOff = () => prefs.get(OFF_KEY) != null;

    const composer = bindComposer(view.querySelector('[data-chat-form]'), async (text, replyTo, attachment) => {
        try {
            const sent = await api.chatSend(text, replyTo, attachment);
            messages = [...messages.filter((m) => m.id !== sent.id), sent];
            show(true);
        } catch (err) {
            toast(errorMessage(err), 'error');
            throw err;
        }
    });

    toggle.addEventListener('change', () => setEnabled(toggle.checked));
    view.querySelector('[data-chat-on]').addEventListener('click', () => setEnabled(true));

    function setEnabled(on) {
        if (on === !isOff()) return;
        if (on) {
            const since = Number(prefs.get(OFF_KEY));
            const n = messages.filter((m) => m.sent_at > since && m.from !== me).length;
            prefs.remove(OFF_KEY);
            toast(n ? t('chat.backOnCount', { n }) : t('chat.backOn'));
        } else {
            prefs.set(OFF_KEY, String(Math.floor(Date.now() / 1000)));
        }
        applyOff();
        show(visible);
        if (on && visible) composer.focus();
    }

    function applyOff() {
        const off = isOff();
        toggle.checked = !off;
        setText('[data-chat-toggle-label]', t(off ? 'chat.off' : 'chat.on'), view);
        item.toggleAttribute('data-off', off);
        view.toggleAttribute('data-off', off);
        offCard.hidden = !off;
        view.querySelector('.talk').inert = off;
        if (off) badge.hidden = true;
    }
    applyOff();

    // During the cutoff: how many messages are waiting in the room.
    function showWaiting() {
        const since = Number(prefs.get(OFF_KEY));
        const n = messages.filter((m) => m.sent_at > since && m.from !== me).length;
        const count = view.querySelector('[data-chat-off-count]');
        count.hidden = n === 0;
        count.textContent = t('chat.offWaiting', { n });
    }

    document.addEventListener('view:show', (event) => {
        visible = event.detail === 'chat';
        if (visible && !isOff()) {
            markRead();
            refresh();
            refreshPeople();
            composer.focus();
        }
    });

    async function refresh() {
        try {
            const reply = await api.chatMessages();
            room = reply.room;
            messages = reply.messages;
            show();
        } catch {
            /* service momentarily unreachable: retry on the next tick */
        }
    }

    function show(toBottom = false) {
        renderMessages(list, messages, { me, toBottom, trust, onReply: (m) => composer.setReply(m), onHide: hide, onMute: mute, onPerson: showCard });
        view.querySelector('[data-chat-empty]').hidden = messages.length > 0;
        if (isOff()) showWaiting();
        else if (visible) markRead();
        else showUnread();
    }

    // Card of a person, on clicking their username: write privately, block.
    function showCard(m, anchor) {
        const person = { user: m.from, pseudo: m.pseudo, online: online.some((p) => p.user === m.from) };
        const publisher = publisherOf.get(m.from);
        openMenu(anchor, [
            personHeader(person),
            menuItem('mail', t('chat.writeTo', { pseudo: m.pseudo }), () => onWriteTo(person)),
            publisher && menuItem('shield', t('trust.openProfile'), () => openPublisherProfile(publisher, m.pseudo)),
            menuItem('reply', t('chat.reply'), () => composer.setReply(m)),
            menuItem('clock', t('mute.actionOf', { pseudo: m.pseudo }), () => mute(m)),
            menuItem('block', t('block.person', { pseudo: m.pseudo }), () => hide(m), { danger: true }),
        ]);
    }

    // Block someone: their messages disappear here and in the listing
    // rooms (the list, to undo, is under the room of
    // each listing).
    // Mute someone for a while (nothing is sent).
    function mute(m) {
        openMuteDialog({
            user: m.from, pseudo: m.pseudo, quote: m.text ?? '',
            onDone: () => { messages = messages.filter((x) => x.from !== m.from); show(); },
        });
    }

    async function hide(m) {
        try {
            await api.chatHide(m.from, m.pseudo);
            messages = messages.filter((x) => x.from !== m.from);
            show();
            toast(t('chat.hidden', { pseudo: m.pseudo }));
        } catch (err) {
            toast(errorMessage(err), 'error');
        }
    }

    // Messages that arrived while we were looking elsewhere (excluding our own).
    const readKey = () => `veldra.chat.lu.${room}`;
    function markRead() {
        const last = messages.at(-1);
        if (last) prefs.set(readKey(), String(last.sent_at));
        badge.hidden = true;
    }
    function showUnread() {
        const seen = Number(prefs.get(readKey()) ?? 0);
        const count = messages.filter((m) => m.sent_at > seen && m.from !== me).length;
        badge.hidden = count === 0;
        badge.textContent = count > 99 ? '99+' : String(count);
    }

    async function refreshPeople() {
        try {
            const all = await api.messagingPeople();
            await refreshTrust(all);
            const everyone = all.filter((p) => p.online && p.user !== me);
            online = everyone;
            // Right panel: also those whose service runs with the application closed.
            showContacts(runningPeople(all, me));
            const people = everyone.filter((p) => p.room === room);
            setText('[data-online-count]', String(people.length + 1), view);
            view.querySelector('[data-chat-people]').replaceChildren(...people.map((p) => personRow(p, {
                action: t('chat.writeTo', { pseudo: p.pseudo }),
                onClick: () => onWriteTo(p),
                trust: trust[p.user],
            })));
            view.querySelector('[data-chat-alone]').hidden = people.length > 0;
        } catch {
            /* same */
        }
    }

    // Levels of the people behind the usernames: only for those whose service
    // links a sharing key. Messages are redrawn when a level changes.
    async function refreshTrust(all) {
        for (const p of all) if (p.publisher) publisherOf.set(p.user, p.publisher);
        const levels = await levelsOf([...publisherOf.values()]);
        const next = {};
        for (const [user, key] of publisherOf) {
            const rank = levels[key.toLowerCase()]?.rank;
            if (rank && user !== me) next[user] = rank;
        }
        const changed = JSON.stringify(next) !== JSON.stringify(trust);
        trust = next;
        if (changed && messages.length) show();
    }

    // Right panel: all the people online or with their service running, whatever the room.
    function showContacts(everyone) {
        document.querySelector('[data-contacts]').replaceChildren(...everyone.slice(0, PANEL_MAX).map((p) => personRow(p, {
            action: t('chat.writeTo', { pseudo: p.pseudo }),
            onClick: () => onWriteTo(p),
        })));
        document.querySelector('[data-contacts-none]').hidden = everyone.length > 0;
        const more = document.querySelector('[data-contacts-more]');
        more.hidden = everyone.length <= PANEL_MAX;
        more.textContent = t('panel.seeAll', { n: everyone.length });
    }

    return {
        start(identity) {
            me = identity.me;
            room = identity.room;
            refresh();
            refreshPeople();
            timer = setInterval(refresh, POLL_MS);
            peopleTimer = setInterval(refreshPeople, PEOPLE_MS);
        },
        stop() {
            clearInterval(timer);
            clearInterval(peopleTimer);
            messages = [];
            list.replaceChildren();
            showContacts([]);
        },
    };
}
