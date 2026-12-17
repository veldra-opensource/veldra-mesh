/**
 * Community › Forum (#230): a forum moderated without moderators.
 *
 * Everything comes signed from the network and is checked by the service;
 * here, every text goes through `el()` (never read as HTML). What the
 * community, a followed list or the filter of this PC folds is never
 * deleted: it is grouped at the bottom, with "Show anyway".
 *
 *  - Topics: categories, list of topics, folded ones at the bottom.
 *  - A topic: replies in threads (one indent, "to X", "+ N more replies"),
 *    "Useful" (just a thank-you, no effect on Trust or folding), report,
 *    reply box with the proof of work and the quota of the day.
 *  - My moderation: my filter, followed lists, my reports, the community
 *    log (what was folded, restored, moved… in the last 30 days).
 *  - Help moderate: reported posts not decided yet, appeals, duplicates.
 *  - The author of a topic: solution, slow mode, fold a reply, close.
 */
import { api, WEB } from './api.js';
import { locale, t } from './i18n.js';
import { el, errorMessage, formatDate, icon, setLoading, toast } from './ui.js';
import { trustChip } from './trust.js';
import { muteLeft, muteTags, openMuteDialog } from './mute.js';

const CATEGORIES = ['help', 'requests', 'veldra', 'talk'];
const REASONS = ['spam', 'abuse', 'scam', 'illegal'];
/** Reasons that do not fold: they move, blur or send to the bottom. */
const SOFT = ['duplicate', 'category', 'spoiler', 'offtopic'];
const SLOW = [2, 10, 60];
const SORTS = ['thread', 'useful', 'recent'];
/** Weight of a report, by forum level (same table as the service). */
const WEIGHT = { tres_fiable: 2, fiable: 1.5, neutre: 1, nouveau: 0.25, douteux: 0, pieges: 0 };
const LEVELS = ['tres_fiable', 'fiable', 'neutre', 'nouveau', 'douteux'];
/** Nested replies shown under a reply before "+ N more replies". */
const SHOWN_CHILDREN = 2;
const MAX_TITLE = 120;
const MAX_TEXT = 5000;

const num = (n) => Number(n ?? 0).toLocaleString(locale(), { maximumFractionDigits: 2 });

function when(secs) {
    const d = new Date(secs * 1000);
    const today = new Date();
    if (d.toDateString() === today.toDateString()) {
        return d.toLocaleTimeString(locale(), { hour: '2-digit', minute: '2-digit' });
    }
    return formatDate(secs);
}

const avatar = (pseudo) => el('span', { class: 'avatar', 'aria-hidden': 'true', text: (pseudo || '?').slice(0, 1).toUpperCase() });
function reasonLabel(why) {
    if (REASONS.includes(why) || ['spoiler', 'sensitive', 'offtopic'].includes(why)) return t(`forum.reason.${why}`);
    if (why?.startsWith('duplicate:')) return t('forum.reason.duplicate');
    if (why?.startsWith('category:')) return t('forum.reason.categoryTo', { cat: t(`forum.cat.${why.slice(9)}`) });
    return why;
}

/** Web addresses in a text. */
const LINK = /\bhttps?:\/\/[^\s<>"]+|\bwww\.[^\s<>"]+/gi;

/** Asks before opening an address written in the forum. */
function openLink(url) {
    const full = url.startsWith('http') ? url : `https://${url}`;
    const go = el('button', { class: 'btn btn--primary', type: 'button', text: t('forum.link.open') });
    const dialog = modal(t('forum.link.title'), [
        el('p', { text: t('forum.link.text') }),
        el('code', { class: 'fo-url', text: full }),
    ], [el('button', { class: 'btn btn--ghost', type: 'button', onclick: () => dialog.close(), text: t('forum.cancel') }), go]);
    go.addEventListener('click', async () => {
        try { await api.forumOpenLink(full); dialog.close(); } catch (err) { toast(errorMessage(err), 'error'); }
    });
}

/** The text of a post; its links clickable when allowed (never as HTML). */
function postText(text, links) {
    const p = el('p', { class: 'fo-msg__text' });
    if (!links || WEB) { p.textContent = text; return p; }
    let at = 0;
    for (const m of text.matchAll(LINK)) {
        const url = m[0].replace(/[.,;:!?)\]]+$/, '');
        p.append(text.slice(at, m.index));
        p.append(el('a', { class: 'fo-link', href: '#', text: url, onclick: (e) => { e.preventDefault(); openLink(url); } }));
        at = m.index + url.length;
    }
    p.append(text.slice(at));
    return p;
}

/** Why something is folded on this PC, in words. */
function foldText(fold) {
    if (fold.by === 'community' && fold.why === 'duplicate') return t('forum.fold.duplicate', { title: fold.detail ?? '', people: fold.people });
    if (fold.by === 'community') {
        return t('forum.fold.community', { why: reasonLabel(fold.why), people: fold.people, weight: num(fold.weight) });
    }
    if (fold.by === 'list') return t('forum.fold.list', { why: fold.why });
    if (fold.by === 'author') return t('forum.fold.author', { why: t(`forum.authorFold.${fold.why}`) });
    return t(`forum.fold.${fold.why}`, { detail: fold.detail ?? '' });
}

/** `extra`: more buttons (contest, original topic…). */
function foldLine(fold, onShow, ...extra) {
    const tone = { community: 'c', list: 'l', filter: 'f', author: 'l' }[fold.by] ?? 'f';
    const ic = { community: 'alert', list: 'bookmark', author: 'layers' }[fold.by] ?? (fold.why === 'muted' ? 'clock' : 'block');
    return el('div', { class: `fo-folded fo-folded--${tone}` },
        icon(ic),
        el('span', { text: foldText(fold) }),
        ...extra,
        el('button', { class: 'fo-link', type: 'button', onclick: onShow, text: t('forum.showAnyway') }));
}

/** A modal window built here (so that index.html only holds the page). */
function modal(title, body, foot, { wide = false } = {}) {
    const dialog = el('dialog', { class: `modal fo-dialog${wide ? ' modal--wide' : ''}` },
        el('div', { class: 'modal__head' },
            el('h2', { class: 'modal__title', text: title }),
            el('button', { class: 'icon-btn', type: 'button', 'aria-label': t('common.close'), title: t('common.close'), onclick: () => dialog.close() }, icon('close'))),
        el('div', { class: 'modal__body fo-modal__body' }, body),
        foot ? el('div', { class: 'fo-modal__foot' }, foot) : null);
    dialog.addEventListener('click', (e) => { if (e.target === dialog) dialog.close(); });
    dialog.addEventListener('close', () => dialog.remove());
    document.body.append(dialog);
    dialog.showModal();
    return dialog;
}

export function initForum() {
    const view = document.querySelector('[data-view="forum"]');
    if (!view) return { shown() {} };
    const body = view.querySelector('[data-forum-body]');
    const tabs = view.querySelectorAll('[data-forum-tab]');
    const followedBadge = view.querySelector('[data-forum-followed]');
    const reviewBadge = view.querySelector('[data-forum-review-count]');
    const reviewTab = view.querySelector('[data-forum-tab="review"]');
    if (reviewTab && WEB) reviewTab.hidden = true;
    const state = {
        tab: 'topics', category: '', topic: null, sort: 'thread', replyTo: null,
        modPage: 'filter', me: null, showFolded: false, revealed: new Set(),
        tools: null, manage: false, closed: false, owner: '', topicCategory: '',
        reviewFilter: 'all', logFilter: 'all',
    };
    let loading = 0;

    const canWrite = () => !WEB;

    function setTab(tab) {
        state.tab = tab;
        tabs.forEach((b) => b.setAttribute('aria-selected', String(b.dataset.forumTab === tab)));
        render();
    }
    tabs.forEach((b) => b.addEventListener('click', () => { state.topic = null; setTab(b.dataset.forumTab); }));
    view.querySelector('[data-forum-new]')?.addEventListener('click', () => newTopic());
    view.querySelector('[data-forum-refresh]')?.addEventListener('click', () => render());

    function fail(err) {
        body.replaceChildren(el('p', { class: 'alert alert--danger', text: errorMessage(err) }));
    }

    async function render() {
        const ticket = ++loading;
        if (!body.childElementCount) body.replaceChildren(el('p', { class: 'muted', text: t('forum.loading') }));
        try {
            let node;
            if (state.tab === 'mod') node = await renderModeration();
            else if (state.tab === 'review') node = await renderReview();
            else if (state.topic) node = await renderTopic();
            else node = await renderTopics();
            if (ticket === loading) body.replaceChildren(node);
        } catch (err) {
            if (ticket === loading) fail(err);
        }
    }

    function openTopic(id) {
        state.topic = id;
        state.replyTo = null;
        state.showFolded = false;
        state.tab = 'topics';
        tabs.forEach((b) => b.setAttribute('aria-selected', String(b.dataset.forumTab === 'topics')));
        render();
        view.scrollIntoView?.({ block: 'start' });
    }

    // ---- Side panel -------------------------------------------------

    function quotaBox(me) {
        if (!me) return null;
        const free = me.quota === null || me.quota === undefined;
        const step = me.days <= 2 ? 0 : me.days <= 4 ? 1 : me.days <= 7 ? 2 : 3;
        const bar = el('div', { class: 'fo-bar' }, el('progress', { max: free ? 1 : me.quota, value: free ? 0 : Math.min(me.used, me.quota) }));
        return el('div', { class: 'fo-quota' },
            el('strong', {}, icon('clock', 'icon--sm'),
                el('span', { text: free ? t('forum.quota.free') : t('forum.quota.limited', { days: me.days, used: me.used, quota: me.quota }) })),
            free ? null : bar,
            el('div', { class: 'fo-ladder' }, [['day12', 5], ['day34', 10], ['day57', 20], ['day8', '∞']].map(([k, n], i) => el('span', { class: i === step ? 'on' : null },
                el('span', { text: t(`forum.quota.${k}`) }), el('b', { text: String(n) })))),
            el('small', {}, el('span', { text: `${t('forum.quota.ladder')} ` }),
                el('button', { class: 'fo-link', type: 'button', onclick: () => limits(me), text: t('forum.quota.how') })));
    }

    function sidePanel(data) {
        const how = [['alert', 'report'], ['shield', 'trust'], ['gauge', 'cost'], ['block', 'filter'], ['bookmark', 'lists']];
        const followed = data.followed ?? [];
        return el('aside', { class: 'fo-side card' },
            el('h2', { text: t('forum.how.title') }),
            el('ul', { class: 'fo-how' }, how.map(([ic, k]) => el('li', {},
                el('span', { class: 'ic' }, icon(ic)),
                el('div', {}, el('b', { text: t(`forum.how.${k}`) }), el('span', { text: t(`forum.how.${k}Text`) }))))),
            quotaBox(data.me),
            data.followed ? el('h2', { text: t('forum.followedLists') }) : null,
            !data.followed ? null : followed.length
                ? el('div', { class: 'fo-subs' }, followed.map((l) => el('div', {}, icon('check-circle'), el('span', { class: 'fo-subs__name', text: l.name }))))
                : el('p', { class: 'muted fo-small', text: t('forum.noFollowed') }));
    }

    function setFollowed(followed) {
        const n = followed?.length ?? 0;
        if (!followedBadge) return;
        followedBadge.hidden = n === 0;
        followedBadge.textContent = t('forum.followedCount', { n });
    }

    // ---- Topics -----------------------------------------------------

    function topicRow(topic) {
        const last = topic.last_at && topic.replies
            ? el('div', { class: 'fo-topic__last' }, el('b', { text: topic.last_pseudo }), el('span', { text: when(topic.last_at) }))
            : el('div', { class: 'fo-topic__last' }, el('span', { text: when(topic.sent_at) }));
        return el('li', {},
            el('button', { class: 'fo-topic', type: 'button', onclick: () => openTopic(topic.id) },
                el('span', { class: 'fo-topic__icon' }, icon('chat')),
                el('div', { class: 'fo-topic__body' },
                    el('p', { class: 'fo-topic__title', text: topic.title }),
                    el('div', { class: 'fo-topic__meta' },
                        el('span', { class: 'fo-cat', text: t(`forum.cat.${topic.category}`) }),
                        el('span', {}, `${t('forum.by')} `, el('b', { text: topic.mine ? t('forum.mine') : topic.author.pseudo })),
                        trustChip(topic.author.level, { short: true }),
                        topic.solved ? el('span', { class: 'fo-pill fo-pill--ok' }, icon('check-circle'), el('span', { text: t('forum.solved') })) : null,
                        topic.closed ? el('span', { class: 'fo-pill' }, icon('lock'), el('span', { text: t('forum.closed') })) : null,
                        topic.moved_from ? el('span', { class: 'fo-tag', text: t('forum.movedFrom', { cat: t(`forum.cat.${topic.moved_from}`) }) }) : null,
                        topic.reports && !topic.fold ? el('span', { class: 'fo-pending' }, icon('alert'), el('span', { text: t('forum.pending', { n: topic.reports }) })) : null)),
                el('div', { class: 'fo-topic__num' }, el('strong', { text: num(topic.replies) }), el('span', { text: t('forum.replies') })),
                last));
    }

    function foldedGroup(count, label, rows) {
        const open = state.showFolded;
        return el('div', { class: 'fo-hidden-group' },
            el('div', { class: 'fo-hidden-group__head' }, icon('layers'),
                el('span', {}, el('b', { text: label }), ` · ${t('forum.foldedHint')}`),
                el('button', { class: 'fo-link', type: 'button', onclick: () => { state.showFolded = !open; render(); }, text: open ? t('forum.hideGroup') : t('forum.showGroup') })),
            open ? rows : null);
    }

    async function renderTopics() {
        const data = await api.forumTopics(state.category);
        state.me = data.me ?? null;
        setFollowed(data.followed);
        const chips = [['', 'all'], ...CATEGORIES.map((c) => [c, c])].map(([value, key]) => el('button', {
            class: 'chip', type: 'button', 'aria-pressed': String(state.category === value),
            onclick: () => { state.category = value; render(); },
            text: t(`forum.cat.${key}`),
        }));
        const list = el('ul', { class: 'fo-list' }, data.topics.map(topicRow));
        const folded = data.folded ?? [];
        const main = el('div', { class: 'fo-main card' },
            el('div', { class: 'fo-cats' }, chips),
            data.topics.length || folded.length ? list : el('p', { class: 'fo-empty muted', text: t('forum.empty') }),
            folded.length ? foldedGroup(folded.length, t('forum.foldedTopics', { n: folded.length }),
                el('ul', { class: 'fo-list' }, folded.map((topic) => el('li', {},
                    el('div', { class: 'fo-folded-topic' },
                        el('p', { class: 'fo-topic__title', text: topic.title }),
                        foldLine(topic.fold, () => openTopic(topic.id),
                            topic.fold.why === 'duplicate' && topic.fold.target
                                ? el('button', { class: 'fo-link', type: 'button', onclick: () => openTopic(topic.fold.target), text: t('forum.seeOriginal') })
                                : null)))))) : null);
        return el('div', { class: 'fo-grid' }, main, sidePanel(data));
    }

    // ---- A topic ----------------------------------------------------

    async function usefulPopover(button, post) {
        button.parentElement.querySelector('.fo-pop')?.remove();
        try {
            const people = await api.forumUsefulPeople(post.id);
            if (!people.length) return;
            const pop = el('div', { class: 'fo-pop', role: 'tooltip' },
                el('b', { text: t('forum.usefulPeople') }),
                el('span', { text: people.slice(0, 20).join(', ') + (people.length > 20 ? '…' : '') }),
                el('small', { text: t('forum.usefulNote') }));
            button.parentElement.append(pop);
            const close = () => { pop.remove(); document.removeEventListener('click', close); };
            setTimeout(() => document.addEventListener('click', close), 0);
        } catch { /* no list this time */ }
    }

    /** Who reported a post and who found it acceptable (signed, public). */
    async function votersPopover(anchor, post) {
        anchor.parentElement.querySelector('.fo-pop')?.remove();
        try {
            const v = await api.forumVoters(post.id ?? post);
            const line = (x) => `${x.pseudo} (${t(`trust.level.${x.level}`)}${x.reason ? ` · ${reasonLabel(x.reason)}` : ''})`;
            const pop = el('div', { class: 'fo-pop', role: 'tooltip' },
                el('b', { text: t('forum.voters.reports') }),
                el('span', { text: v.reports.length ? v.reports.slice(0, 20).map(line).join(', ') : '—' }),
                v.ok.length ? el('b', { text: t('forum.voters.ok') }) : null,
                v.ok.length ? el('span', { text: v.ok.slice(0, 20).map(line).join(', ') }) : null,
                el('small', { text: t('forum.voters.note') }));
            anchor.parentElement.append(pop);
            const close = () => { pop.remove(); document.removeEventListener('click', close); };
            setTimeout(() => document.addEventListener('click', close), 0);
        } catch (err) { toast(errorMessage(err), 'error'); }
    }

    /** Buttons of the topic's author under a reply ("manage my topic"). */
    function ownerTools(post) {
        if (!state.tools || !state.manage || post.is_topic || post.mine) return null;
        const solved = state.tools.solved === post.id;
        return el('div', { class: 'fo-owner' },
            el('button', { class: `btn btn--ghost btn--sm${solved ? ' fo-btn-ok' : ''}`, type: 'button',
                onclick: () => tool('solved', post.id, '', !solved, solved ? t('forum.own.unsolvedDone') : t('forum.own.solvedDone')) },
            icon('check-circle', 'icon--sm'), el('span', { text: solved ? t('forum.own.unsolve') : t('forum.own.solve') })),
            el('button', { class: 'btn btn--ghost btn--sm', type: 'button', onclick: () => authorFold(post) },
                icon('layers', 'icon--sm'), el('span', { text: t('forum.own.fold') })));
    }

    async function tool(kind, target, reason, on, done) {
        try {
            await api.forumTool(kind, target, reason, on);
            if (done) toast(done, 'success');
            render();
        } catch (err) { toast(errorMessage(err), 'error'); }
    }

    function postNode(post, { child = false, target = false } = {}) {
        if (post.fold && !state.revealed.has(post.id)) {
            const extra = [];
            if (post.fold.why === 'duplicate' && post.fold.target) {
                extra.push(el('button', { class: 'fo-link', type: 'button', onclick: () => openTopic(post.fold.target), text: t('forum.seeOriginal') }));
            }
            if (post.mine && post.fold.by === 'community' && post.appeal === '' && canWrite()) {
                extra.push(el('button', { class: 'fo-link', type: 'button', onclick: () => appeal(post), text: t('forum.appeal.contest') }));
            } else if (post.mine && post.appeal) {
                extra.push(el('span', { class: 'fo-tag', text: t('forum.appeal.sent') }));
            }
            if (state.tools && post.fold.by === 'author' && canWrite()) {
                extra.push(el('button', { class: 'fo-link', type: 'button', onclick: () => tool('author_fold', post.id, '', false, t('forum.own.unfoldDone')), text: t('forum.own.unfold') }));
            }
            return el('li', { class: 'fo-msg fo-msg--folded' },
                foldLine(post.fold, () => { state.revealed.add(post.id); render(); }, ...extra));
        }
        const useful = el('button', {
            class: `fo-useful${post.useful_mine ? ' fo-useful--on' : ''}`, type: 'button',
            title: t('forum.usefulTitle'), 'aria-pressed': String(post.useful_mine), disabled: post.mine || !canWrite(),
            onclick: async () => {
                try {
                    await api.forumUseful(post.id, !post.useful_mine);
                    render();
                } catch (err) { toast(errorMessage(err), 'error'); }
            },
        }, icon('heart'), el('span', { text: t('forum.useful') }), post.useful ? el('span', { class: 'fo-useful__n', text: num(post.useful) }) : null);
        const who = post.useful ? el('button', { class: 'fo-link fo-who', type: 'button', onclick: (e) => { e.stopPropagation(); usefulPopover(useful, post); }, text: t('forum.usefulPeople') }) : null;
        const replyBtn = canWrite() && !state.closed ? el('button', { class: 'fo-reply-link', type: 'button', onclick: () => { state.replyTo = post; render(); } }, icon('reply'), el('span', { text: t('forum.reply') })) : null;
        let flag = null;
        let mute = null;
        if (!post.mine && canWrite()) {
            flag = post.reported_mine
                ? el('button', { class: 'btn btn--ghost btn--sm fo-flag', type: 'button', title: t('forum.withdraw'), onclick: () => withdrawReport(post) }, icon('alert', 'icon--sm'), el('span', { text: t('forum.reported') }))
                : el('button', { class: 'btn btn--ghost btn--sm', type: 'button', onclick: () => report(post) }, icon('alert', 'icon--sm'), el('span', { text: t('forum.report') }));
            mute = el('button', { class: 'icon-btn icon-btn--sm', type: 'button', title: t('mute.action'), 'aria-label': t('mute.action'),
                onclick: () => openMuteDialog({ user: post.author.key, pseudo: post.author.pseudo, quote: post.text, onDone: () => render() }) }, icon('clock'));
        }
        const meta = el('div', { class: 'fo-msg__meta' },
            el('b', { text: post.mine ? t('forum.mine') : post.author.pseudo }),
            trustChip(post.author.level, { short: true }),
            post.nested && post.parent_pseudo ? el('span', { class: 'fo-to' }, icon('reply'), el('span', { text: t('forum.to', { pseudo: post.parent_pseudo }) })) : null,
            post.solved ? el('span', { class: 'fo-solved-tag' }, icon('check-circle'), el('span', { text: t('forum.solvedBy', { pseudo: state.owner ?? '' }) })) : null,
            el('time', { datetime: new Date(post.sent_at * 1000).toISOString(), text: when(post.sent_at) }),
            post.best ? el('span', { class: 'fo-best' }, icon('star'), el('span', { text: t('forum.best') })) : null);
        let text = postText(post.text, post.links);
        if (post.blur && !state.revealed.has(post.id)) {
            text = el('div', { class: 'fo-blur' }, text,
                el('div', {}, icon('alert'), el('span', { text: t(`forum.blur.${post.blur}`) }),
                    el('button', { class: 'fo-link', type: 'button', onclick: () => { state.revealed.add(post.id); render(); }, text: t('forum.blur.show') })));
        }
        const pending = post.reports && !post.fold
            ? el('button', { class: 'fo-pending', type: 'button', title: t('forum.voters.reports'), onclick: (e) => { e.stopPropagation(); votersPopover(e.currentTarget, post); } },
                icon('alert'), el('span', { text: t('forum.pending', { n: post.reports }) }))
            : null;
        const node = el('li', { class: `fo-msg${target ? ' fo-msg--target' : ''}${child ? ' fo-msg--child' : ''}${post.solved ? ' fo-msg--solved' : ''}` },
            avatar(post.author.pseudo),
            el('div', { class: 'fo-msg__main' },
                meta,
                text,
                post.sunk ? el('span', { class: 'fo-tag', text: t('forum.sunk') }) : null,
                pending,
                el('div', { class: 'fo-bottom-row' }, useful, who, replyBtn),
                ownerTools(post)),
            el('div', { class: 'fo-msg__acts' }, mute, flag));
        return node;
    }

    /** Replies grouped under the reply they answer (one indent only). */
    function threads(replies) {
        const groups = [];
        for (const p of replies) {
            if (p.nested && groups.length) groups[groups.length - 1].children.push(p);
            else groups.push({ root: p, children: [] });
        }
        return groups;
    }

    function groupNode(group, expanded) {
        const target = state.replyTo?.id;
        const kids = expanded.has(group.root.id) ? group.children : group.children.slice(0, SHOWN_CHILDREN);
        const rest = group.children.length - kids.length;
        return [
            postNode(group.root, { target: target === group.root.id }),
            group.children.length ? el('li', { class: 'fo-children-wrap' }, el('ul', { class: 'fo-children' },
                kids.map((p) => postNode(p, { child: true, target: target === p.id })),
                rest > 0 ? el('li', {}, el('button', {
                    class: 'fo-more-replies', type: 'button',
                    onclick: () => { expanded.add(group.root.id); render(); },
                    text: t('forum.moreReplies', { n: rest }),
                })) : null)) : null,
        ];
    }

    const expanded = new Set();

    function composer(data) {
        if (!canWrite()) return el('p', { class: 'fo-compose fo-compose--off muted', text: t('forum.webReadOnly') });
        if (!data.me) return el('p', { class: 'fo-compose fo-compose--off muted', text: t('forum.signedOut') });
        if (state.closed) return el('p', { class: 'fo-compose fo-compose--off fo-closed' }, icon('lock'), el('span', { text: t('forum.closedText') }));
        const area = el('textarea', { class: 'input', rows: '3', maxlength: String(MAX_TEXT), placeholder: t('forum.replyTopic'), 'aria-label': t('forum.reply') });
        const send = el('button', { class: 'btn btn--primary', type: 'submit' }, icon('send', 'icon--sm'), el('span', { text: t('forum.send') }));
        const reply = state.replyTo;
        const me = data.me;
        const free = me.quota === null || me.quota === undefined;
        const form = el('form', { class: 'fo-compose' },
            reply ? el('div', { class: 'fo-replying' }, icon('reply'),
                el('span', {}, `${t('forum.replyingTo')} `, el('b', { text: reply.author.pseudo })),
                el('span', { class: 'q', text: reply.text }),
                el('button', { class: 'fo-link', type: 'button', onclick: () => { state.replyTo = null; render(); }, text: t('forum.cancel') })) : null,
            el('div', { class: 'fo-compose__row' }, area, send),
            el('div', { class: 'fo-compose__info' },
                data.topic.slow ? el('span', {}, icon('clock'), el('span', {
                    text: data.wait > 0 ? t('forum.slow.wait', { n: Math.ceil(data.wait / 60) }) : t('forum.slow.on', { n: data.topic.slow }),
                })) : null,
                el('span', {}, icon('gauge'), el('span', { text: t('forum.pow') })),
                el('span', {}, icon('clock'), el('span', { text: free ? t('forum.quota.free') : t('forum.quota.limited', { days: me.days, used: me.used, quota: me.quota }) }))));
        form.addEventListener('submit', async (e) => {
            e.preventDefault();
            const text = area.value.trim();
            if (!text) return;
            setLoading(send, true);
            send.querySelector('span').textContent = t('forum.working');
            try {
                await api.forumPost({ topic: state.topic, parent: reply && !reply.is_topic ? reply.id : null, text });
                state.replyTo = null;
                toast(t('forum.sent'), 'success');
                render();
            } catch (err) {
                toast(errorMessage(err), 'error');
                setLoading(send, false);
                send.querySelector('span').textContent = t('forum.send');
            }
        });
        if (reply) setTimeout(() => area.focus(), 0);
        return form;
    }

    async function renderTopic() {
        let data;
        try {
            data = await api.forumTopic(state.topic, state.sort);
        } catch (err) {
            state.topic = null;
            toast(errorMessage(err) || t('forum.notFound'), 'error');
            return renderTopics();
        }
        state.me = data.me ?? null;
        const topic = data.topic;
        state.tools = data.tools ?? null;
        state.closed = topic.closed && !topic.mine;
        state.owner = topic.mine ? t('forum.mine') : topic.author.pseudo;
        state.topicCategory = topic.category;
        if (!state.tools) state.manage = false;
        const [first, ...replies] = data.posts;
        const sortBar = el('div', { class: 'segmented', role: 'radiogroup', 'aria-label': t('forum.sort.thread') },
            SORTS.map((s) => {
                const input = el('input', { type: 'radio', name: 'forum-sort', value: s, checked: state.sort === s });
                input.addEventListener('change', () => { state.sort = s; render(); });
                return el('label', {}, input, el('span', { text: t(`forum.sort.${s}`) }));
            }));
        const pill = (ic, text, tone = '') => el('span', { class: `fo-pill${tone ? ` fo-pill--${tone}` : ''}` }, icon(ic), el('span', { text }));
        const head = el('div', { class: 'fo-thead' },
            el('button', { class: 'fo-back', type: 'button', onclick: () => { state.topic = null; state.manage = false; render(); } }, icon('chevron'), el('span', { text: t('forum.back') })),
            el('div', { class: 'fo-thead__row' },
                el('h2', { text: topic.title }),
                state.tools && canWrite() ? manageButton(topic) : null),
            el('div', { class: 'fo-topic__meta' },
                el('span', { class: 'fo-cat', text: t(`forum.cat.${topic.category}`) }),
                topic.moved_from ? el('span', { class: 'fo-tag', text: t('forum.movedFrom', { cat: t(`forum.cat.${topic.moved_from}`) }) }) : null,
                topic.solved ? pill('check-circle', t('forum.solved'), 'ok') : null,
                topic.slow ? pill('clock', t('forum.slow.pill', { n: topic.slow }), 'warn') : null,
                topic.closed ? pill('lock', t('forum.closed')) : null,
                el('span', { text: `${num(topic.replies)} ${t('forum.replies')}` })),
            state.manage ? el('div', { class: 'fo-info' }, icon('info'), el('span', { text: t('forum.own.manageHint') }),
                el('button', { class: 'fo-link', type: 'button', onclick: () => { state.manage = false; render(); }, text: t('forum.own.done') })) : null);
        const groups = state.sort === 'recent' ? replies.map((p) => ({ root: p, children: [] })) : threads(replies);
        const posts = el('ul', { class: 'fo-posts' },
            postNode(first, { target: state.replyTo?.id === first.id }),
            groups.flatMap((g) => groupNode(g, expanded)));
        const folded = data.folded ?? [];
        const main = el('div', { class: 'fo-main card' },
            head,
            el('div', { class: 'fo-sortbar' }, sortBar),
            posts,
            folded.length ? foldedGroup(folded.length, t('forum.foldedReplies', { n: folded.length }),
                el('ul', { class: 'fo-posts' }, folded.map((p) => postNode(p)))) : null,
            composer(data));
        return el('div', { class: 'fo-grid' }, main, state.tools ? ownerPanel() : sidePanel({ me: data.me, followed: null }));
    }

    /** What the author of a topic can do in it (side panel). */
    function ownerPanel() {
        const how = [['check-circle', 'solve'], ['clock', 'slow'], ['layers', 'fold'], ['shield', 'guard']];
        return el('aside', { class: 'fo-side card' },
            el('h2', { text: t('forum.own.title') }),
            el('ul', { class: 'fo-how' }, how.map(([ic, k]) => el('li', {},
                el('span', { class: 'ic' }, icon(ic)),
                el('div', {}, el('b', { text: t(`forum.own.how.${k}`) }), el('span', { text: t(`forum.own.how.${k}Text`) }))))),
            state.tools.folds_ignored ? el('p', { class: 'alert alert--warning', text: t('forum.own.lost') }) : null,
            el('div', { class: 'fo-info' }, icon('info'), el('span', { text: t('forum.own.blurNote') })));
    }

    /** "Manage my topic": the menu of its author. */
    function manageButton(topic) {
        const button = el('button', { class: 'btn btn--ghost btn--sm', type: 'button', 'aria-haspopup': 'true' },
            icon('settings', 'icon--sm'), el('span', { text: t('forum.own.manage') }));
        const item = (ic, title, help, onclick, extra) => el('button', { type: 'button', onclick: () => { menu.remove(); onclick(); } },
            icon(ic), el('span', {}, el('b', { text: title }), el('small', { text: help }), extra ? el('em', { text: extra }) : null));
        let menu = null;
        button.addEventListener('click', (e) => {
            e.stopPropagation();
            if (menu?.isConnected) { menu.remove(); return; }
            menu = el('div', { class: 'fo-menu', role: 'menu' },
                el('div', { class: 'fo-menu__h', text: t('forum.own.yours') }),
                item('check-circle', t('forum.own.solveTitle'), t('forum.own.solveHelp'), () => { state.manage = true; render(); }),
                item('clock', t('forum.own.slowTitle'), t('forum.own.slowHelp'), () => slowMode(topic), topic.slow ? t('forum.own.slowOn', { n: topic.slow }) : null),
                item('layers', t('forum.own.foldTitle'), t('forum.own.foldHelp'), () => { state.manage = true; render(); }),
                topic.closed
                    ? item('lock', t('forum.own.reopenTitle'), t('forum.own.reopenHelp'), () => tool('closed', topic.id, '', false, t('forum.own.reopened')))
                    : item('lock', t('forum.own.closeTitle'), t('forum.own.closeHelp'), () => tool('closed', topic.id, '', true, t('forum.own.closedDone'))));
            button.parentElement.append(menu);
            const close = (ev) => { if (!menu.contains(ev.target)) { menu.remove(); document.removeEventListener('click', close); } };
            setTimeout(() => document.addEventListener('click', close), 0);
        });
        return el('div', { class: 'fo-own' }, button);
    }

    function slowMode(topic) {
        let chosen = topic.slow ?? 10;
        const options = el('div', { class: 'fo-reasons fo-reasons--4' }, [...SLOW, 0].map((n) => {
            const input = el('input', { type: 'radio', name: 'forum-slow', value: String(n), checked: n === (topic.slow ?? 10) });
            const label = el('label', { class: `fo-opt${input.checked ? ' fo-opt--on' : ''}` }, input,
                el('span', {}, el('b', { text: n ? t('forum.own.slowN', { n }) : t('forum.own.slowOff') }), el('small', { text: n ? t('forum.own.slowNHelp', { n }) : t('forum.own.slowOffHelp') })));
            input.addEventListener('change', () => {
                chosen = n;
                options.querySelectorAll('.fo-opt').forEach((o) => o.classList.toggle('fo-opt--on', o === label));
            });
            return label;
        }));
        const go = el('button', { class: 'btn btn--primary', type: 'button', text: t('forum.own.apply') });
        const dialog = modal(t('forum.own.slowTitle'), [el('p', { text: t('forum.own.slowText') }), options],
            [el('button', { class: 'btn btn--ghost', type: 'button', onclick: () => dialog.close(), text: t('forum.cancel') }), go]);
        go.addEventListener('click', async () => {
            dialog.close();
            if (chosen) await tool('slow', topic.id, String(chosen), true, t('forum.own.slowDone', { n: chosen }));
            else await tool('slow', topic.id, '', false, t('forum.own.slowOffDone'));
        });
    }

    function authorFold(post) {
        let why = 'offtopic';
        const options = el('div', { class: 'fo-reasons' }, ['offtopic', 'abuse'].map((r) => {
            const input = el('input', { type: 'radio', name: 'forum-afold', value: r, checked: r === why });
            const label = el('label', { class: `fo-opt${r === why ? ' fo-opt--on' : ''}` }, input,
                el('span', {}, el('b', { text: t(`forum.authorFold.${r}`) }), el('small', { text: t(`forum.authorFold.${r}Help`) })));
            input.addEventListener('change', () => {
                why = r;
                options.querySelectorAll('.fo-opt').forEach((o) => o.classList.toggle('fo-opt--on', o === label));
            });
            return label;
        }));
        const go = el('button', { class: 'btn btn--primary', type: 'button' }, icon('layers', 'icon--sm'), el('span', { text: t('forum.own.fold') }));
        const dialog = modal(t('forum.own.foldTitle'), [
            el('div', { class: 'fo-quote' }, el('b', { text: post.author.pseudo }), el('span', { text: post.text.slice(0, 280) })),
            options,
            el('div', { class: 'fo-info' }, icon('shield'), el('span', { text: t('forum.own.how.guardText') })),
        ], [el('button', { class: 'btn btn--ghost', type: 'button', onclick: () => dialog.close(), text: t('forum.cancel') }), go]);
        go.addEventListener('click', async () => {
            dialog.close();
            await tool('author_fold', post.id, why, true, t('forum.own.foldDone'));
        });
    }

    // ---- Windows ----------------------------------------------------

    function newTopic() {
        if (!canWrite()) { toast(t('forum.webReadOnly')); return; }
        const category = el('select', { class: 'input select', name: 'category' },
            CATEGORIES.map((c) => el('option', { value: c, selected: c === (state.category || 'help'), text: t(`forum.cat.${c}`) })));
        const title = el('input', { class: 'input', name: 'title', maxlength: String(MAX_TITLE), required: true });
        const text = el('textarea', { class: 'input', name: 'text', rows: '7', maxlength: String(MAX_TEXT), required: true });
        const publish = el('button', { class: 'btn btn--primary', type: 'button' }, icon('send', 'icon--sm'), el('span', { text: t('forum.new.publish') }));
        const error = el('p', { class: 'alert alert--danger', hidden: true });
        const dialog = modal(t('forum.new.title'), [
            el('label', { class: 'field' }, el('span', { class: 'field__label', text: t('forum.new.category') }), category),
            el('label', { class: 'field' }, el('span', { class: 'field__label', text: t('forum.new.subject') }), title),
            el('label', { class: 'field' }, el('span', { class: 'field__label', text: t('forum.new.text') }), text),
            el('div', { class: 'fo-info' }, icon('gauge'), el('span', { text: `${t('forum.pow')}. ${t('forum.new.rules')}` })),
            error,
        ], [el('button', { class: 'btn btn--ghost', type: 'button', onclick: () => dialog.close(), text: t('forum.cancel') }), publish]);
        publish.addEventListener('click', async () => {
            if (!title.value.trim() || !text.value.trim()) { (title.value.trim() ? text : title).focus(); return; }
            setLoading(publish, true);
            error.hidden = true;
            try {
                const post = await api.forumPost({ category: category.value, title: title.value.trim(), text: text.value.trim() });
                dialog.close();
                toast(t('forum.sent'), 'success');
                openTopic(post.id);
            } catch (err) {
                error.textContent = errorMessage(err);
                error.hidden = false;
                setLoading(publish, false);
            }
        });
        setTimeout(() => title.focus(), 0);
    }

    /** Report a post: folding reasons, and those that move, blur or sink. */
    function report(post) {
        const level = state.me?.level ?? 'nouveau';
        // Duplicate and category concern a topic; off topic, a reply.
        const soft = SOFT.filter((r) => (post.is_topic ? r !== 'offtopic' : !['duplicate', 'category'].includes(r)));
        let reason = 'spam';
        let blurKind = 'spoiler';
        let original = null;
        let category = CATEGORIES.find((c) => c !== state.topicCategory) ?? 'help';
        const extra = el('div', { class: 'fo-extra' });
        const info = el('div', { class: 'fo-info' });
        const send = el('button', { class: 'btn btn--danger', type: 'button' }, icon('alert', 'icon--sm'), el('span', { text: t('forum.rep.send') }));
        const option = (r, isSoft) => {
            const input = el('input', { type: 'radio', name: 'forum-reason', value: r, checked: r === reason });
            const label = el('label', { class: `fo-opt${r === reason ? ' fo-opt--on' : ''}` }, input,
                el('span', {}, el('b', { text: t(`forum.reason.${r === 'spoiler' ? 'spoilerOrSensitive' : r}`) }),
                    el('small', { text: isSoft ? t(`forum.reasonHelp.${r}`) : t('forum.reasonHelp.folds') })));
            input.addEventListener('change', () => {
                reason = r;
                label.parentElement.querySelectorAll('.fo-opt').forEach((o) => o.classList.toggle('fo-opt--on', o === label));
                showExtra();
            });
            return label;
        };
        function showExtra() {
            const isSoft = SOFT.includes(reason);
            send.className = `btn ${isSoft ? 'btn--primary' : 'btn--danger'}`;
            send.replaceChildren(icon(isSoft ? 'layers' : 'alert', 'icon--sm'), el('span', { text: t(`forum.rep.send${isSoft ? `.${reason}` : ''}`) }));
            info.replaceChildren(icon('info'), el('span', { text: t(isSoft ? `forum.rep.soft.${reason}` : 'forum.rep.rule1') }));
            if (reason === 'duplicate') {
                const search = el('input', { class: 'input', placeholder: t('forum.rep.searchOriginal'), 'aria-label': t('forum.rep.original') });
                const found = el('div', { class: 'fo-found-list' });
                const fill = async () => {
                    const words = search.value.trim().toLowerCase();
                    try {
                        const list = (await api.forumTopics('')).topics.filter((tp) => tp.id !== post.id && (!words || tp.title.toLowerCase().includes(words))).slice(0, 5);
                        found.replaceChildren(...list.map((tp) => el('button', {
                            class: `fo-found${original === tp.id ? ' fo-found--on' : ''}`, type: 'button',
                            onclick: () => { original = tp.id; fill(); },
                        }, icon(original === tp.id ? 'check-circle' : 'layers'), el('span', {}, el('b', { text: tp.title }),
                            ` · ${t(`forum.cat.${tp.category}`)}${tp.solved ? ` · ${t('forum.solved')}` : ''} · ${num(tp.replies)} ${t('forum.replies')}`))));
                        if (!list.length) found.replaceChildren(el('small', { class: 'muted', text: t('forum.rep.noOriginal') }));
                    } catch { /* keep the list */ }
                };
                search.addEventListener('input', fill);
                fill();
                extra.replaceChildren(el('div', { class: 'fo-field' }, el('label', { text: t('forum.rep.original') }), search, found));
            } else if (reason === 'category') {
                const select = el('select', { class: 'input select', 'aria-label': t('forum.rep.category') },
                    CATEGORIES.filter((c) => c !== state.topicCategory).map((c) => el('option', { value: c, selected: c === category, text: t(`forum.cat.${c}`) })));
                select.addEventListener('change', () => { category = select.value; });
                extra.replaceChildren(el('div', { class: 'fo-field' }, el('label', { text: t('forum.rep.category') }), select));
            } else if (reason === 'spoiler') {
                extra.replaceChildren(el('div', { class: 'fo-seg fo-seg--inline', role: 'radiogroup' }, ['spoiler', 'sensitive'].map((k) => {
                    const input = el('input', { type: 'radio', name: 'forum-blur', value: k, checked: blurKind === k });
                    input.addEventListener('change', () => { blurKind = k; extra.querySelectorAll('label').forEach((l) => l.classList.toggle('on', l.contains(input))); });
                    return el('label', { class: blurKind === k ? 'on' : null }, el('b', {}, input, el('span', { text: t(`forum.reason.${k}`) })));
                })));
            } else {
                extra.replaceChildren();
            }
        }
        const block = el('input', { type: 'checkbox' });
        const dialog = modal(post.is_topic ? t('forum.rep.titleTopic') : t('forum.rep.title'), [
            el('div', { class: 'fo-quote' }, el('b', { text: post.author.pseudo }), el('span', { text: post.text.slice(0, 280) })),
            el('p', { text: t('forum.rep.intro') }),
            el('div', { class: 'fo-reasons' }, REASONS.map((r) => option(r, false)), soft.map((r) => option(r, true))),
            extra,
            el('div', { class: 'fo-weight' },
                el('div', { class: 'fo-weight__top' }, trustChip(level), el('span', { text: t('forum.rep.weight') }), el('strong', { text: num(WEIGHT[level] ?? 0) })),
                el('div', { class: 'fo-scale' }, LEVELS.map((l) => el('div', { class: l === level ? 'me' : null },
                    el('b', { text: num(WEIGHT[l]) }), el('span', { text: t(`trust.level.${l}`) })))),
                el('small', { class: 'muted', text: t('forum.rep.weightHelp') })),
            info,
            el('ul', { class: 'fo-rules' }, ['rule2', 'rule3'].map((k) => el('li', {}, icon('check-circle'), el('span', { text: t(`forum.rep.${k}`) })))),
            el('label', { class: 'check' }, block, el('span', { text: t('forum.rep.block', { pseudo: post.author.pseudo }) })),
        ], [el('button', { class: 'btn btn--ghost', type: 'button', onclick: () => dialog.close(), text: t('forum.cancel') }), send]);
        showExtra();
        send.addEventListener('click', async () => {
            let wire = reason;
            if (reason === 'duplicate') {
                if (!original) { toast(t('forum.rep.pickOriginal'), 'error'); return; }
                wire = `duplicate:${original}`;
            } else if (reason === 'category') {
                wire = `category:${category}`;
            } else if (reason === 'spoiler') {
                wire = blurKind;
            }
            setLoading(send, true);
            try {
                await api.forumReport(post.id, wire, true);
                if (block.checked) await api.forumBlock(post.author.key, post.author.pseudo, true);
                dialog.close();
                toast(t('forum.rep.done'), 'success');
                render();
            } catch (err) {
                toast(errorMessage(err), 'error');
                setLoading(send, false);
            }
        });
    }

    /** Contest the fold of my post: once, in one sentence. */
    function appeal(post) {
        const fold = post.fold;
        const text = el('textarea', { class: 'input', rows: '3', maxlength: '300', 'aria-label': t('forum.appeal.label') });
        const go = el('button', { class: 'btn btn--primary', type: 'button' }, icon('send', 'icon--sm'), el('span', { text: t('forum.appeal.send') }));
        const dialog = modal(t('forum.appeal.title'), [
            el('div', { class: 'fo-quote' }, el('b', { text: t('forum.mine') }), el('span', { text: post.text.slice(0, 280) })),
            el('div', { class: 'fo-cols' },
                el('div', { class: 'fo-box' }, el('h4', {}, icon('alert'), el('span', { text: t('forum.appeal.why') })),
                    el('p', { text: t('forum.appeal.whyText', { why: reasonLabel(fold.why), people: fold.people, weight: num(fold.weight) }) }),
                    el('p', { text: t('forum.appeal.nothingLost') })),
                el('div', { class: 'fo-box' }, el('h4', {}, icon('reply'), el('span', { text: t('forum.appeal.contest') })),
                    el('ul', { class: 'fo-steps-list' }, [1, 2, 3].map((n) => el('li', {}, el('span', { text: String(n) }), el('span', { text: t(`forum.appeal.step${n}`) })))))),
            el('label', { class: 'field' }, el('span', { class: 'field__label', text: t('forum.appeal.label') }), text),
            el('div', { class: 'fo-info' }, icon('info'), el('span', { text: t('forum.appeal.cost') })),
        ], [el('button', { class: 'btn btn--ghost', type: 'button', onclick: () => dialog.close(), text: t('forum.appeal.keep') }), go], { wide: true });
        go.addEventListener('click', async () => {
            if (!text.value.trim()) { text.focus(); return; }
            setLoading(go, true);
            try {
                await api.forumAppeal(post.id, text.value.trim());
                dialog.close();
                toast(t('forum.appeal.done'), 'success');
                render();
            } catch (err) {
                toast(errorMessage(err), 'error');
                setLoading(go, false);
            }
        });
        setTimeout(() => text.focus(), 0);
    }

    async function withdrawReport(post) {
        try {
            await api.forumReport(post.id, '', false);
            toast(t('forum.rep.withdrawn'), 'success');
            render();
        } catch (err) { toast(errorMessage(err), 'error'); }
    }

    function limits(me) {
        const steps = [['day12', 5], ['day34', 10], ['day57', 20], ['day8', null]];
        const signs = ['junk', 'burst', 'masked', 'blocked'];
        const hit = { junk: me?.penalty?.junk, burst: me?.penalty?.burst, masked: me?.penalty?.masked_topics, blocked: me?.penalty?.blocked };
        const dialog = modal(t('forum.lim.title'), el('div', { class: 'fo-cols' },
            el('div', { class: 'fo-box' },
                el('h4', {}, icon('clock'), el('span', { text: t('forum.lim.quotaTitle') })),
                el('p', { text: t('forum.lim.quotaText') }),
                el('div', { class: 'fo-steps' }, steps.map(([k, n]) => el('div', {},
                    el('span', { text: t(`forum.quota.${k}`) }),
                    el('progress', { max: 20, value: n ?? 20 }),
                    el('b', { text: n === null ? t('forum.lim.unlimited') : String(n) }))))),
            el('div', { class: 'fo-box' },
                el('h4', {}, icon('shield'), el('span', { text: t('forum.lim.spamTitle') })),
                el('p', { text: t('forum.lim.spamText') }),
                signs.map((s) => el('div', { class: 'fo-sig' }, icon('alert'), el('span', { text: t(`forum.lim.${s}`) }),
                    hit[s] ? el('em', { text: t('forum.lim.hit') }) : el('span'))),
                el('p', { text: t('forum.lim.after') }),
                me ? el('div', { class: 'fo-info' }, icon('user'), el('span', {},
                    el('b', { text: `${t('forum.lim.yours')} ` }), trustChip(me.level, { short: true }),
                    ` ${me.penalty?.notches ? '' : t('forum.lim.clean')}`)) : null)),
        null, { wide: true });
        return dialog;
    }

    // ---- Help moderate ----------------------------------------------

    function setReviewCount(n) {
        if (!reviewBadge) return;
        reviewBadge.hidden = !n;
        reviewBadge.textContent = String(n);
    }

    /** Opinion on a post of the queue. `kind`: "ok", "fold" or "skip". */
    async function judge(item, kind) {
        try {
            if (kind === 'ok') await api.forumOk(item.post, true);
            else if (kind === 'skip') await api.forumReviewSkip(item.post);
            else {
                const reason = item.kind === 'duplicate' ? `duplicate:${item.target}`
                    : item.kind === 'category' ? `category:${item.target}` : item.reason;
                await api.forumReport(item.post, reason, true);
            }
            toast(t(kind === 'skip' ? 'forum.rev.skipped' : 'forum.rev.thanks'), 'success');
        } catch (err) { toast(errorMessage(err), 'error'); }
        render();
    }

    function reviewItem(item) {
        const act = (cls, ic, label, kind) => el('button', { class: `btn btn--ghost ${cls}`, type: 'button', onclick: () => judge(item, kind) },
            ic ? icon(ic, 'icon--sm') : null, el('span', { text: label }));
        const where = item.is_topic
            ? t('forum.rev.topic', { title: item.topic_title, cat: t(`forum.cat.${item.category}`) })
            : t('forum.rev.in', { title: item.topic_title, cat: t(`forum.cat.${item.category}`) });
        const status = {
            reported: t('forum.rev.reportedAs', { why: reasonLabel(item.reason) }),
            appealed: t('forum.rev.appealedAs', { why: reasonLabel(item.reason) }),
            duplicate: t('forum.rev.proposedDuplicate'),
            category: t('forum.rev.proposedCategory', { cat: t(`forum.cat.${item.target}`) }),
        }[item.kind];
        const share = (w) => `${Math.min(100, Math.round((w / Math.max(item.needed, item.overturn, item.weight + item.ok_weight)) * 100))}%`;
        const meter = item.kind === 'appealed'
            ? el('div', { class: 'fo-meter' }, el('span', { text: t('forum.rev.foldedWeight', { weight: num(item.weight) }) }),
                el('div', { class: 'bar' }, el('i', { style: `width:${share(item.weight)}` }), el('u', { style: `width:${share(item.ok_weight)}` })),
                el('span', { text: t('forum.rev.okWeight', { weight: num(item.ok_weight), need: num(item.overturn) }) }))
            : el('div', { class: 'fo-meter' }, el('span', { text: t('forum.rev.weight', { n: item.people, weight: num(item.weight) }) }),
                el('div', { class: 'bar' }, el('i', { style: `width:${share(item.weight)}` }), item.ok_weight ? el('u', { style: `width:${share(item.ok_weight)}` }) : null),
                el('span', { text: t('forum.rev.need', { need: num(item.needed) }) }));
        const actions = {
            reported: [act('fo-btn-ok', 'check-circle', t('forum.rev.acceptable'), 'ok'), act('fo-btn-no', 'alert', t('forum.rev.fold'), 'fold')],
            appealed: [act('fo-btn-ok', 'check-circle', t('forum.rev.unfold'), 'ok'), act('fo-btn-no', 'layers', t('forum.rev.keepFolded'), 'fold')],
            duplicate: [act('fo-btn-ok', 'check-circle', t('forum.rev.isDuplicate'), 'fold'), act('', null, t('forum.rev.notDuplicate'), 'ok')],
            category: [act('fo-btn-ok', 'check-circle', t('forum.rev.moveIt'), 'fold'), act('', null, t('forum.rev.leaveIt'), 'ok')],
        }[item.kind];
        return el('div', { class: 'fo-q' },
            el('div', { class: 'fo-q__top' }, avatar(item.author.pseudo), el('b', { text: item.author.pseudo }), trustChip(item.author.level, { short: true }),
                el('button', { class: 'fo-link', type: 'button', onclick: () => openTopic(item.topic), text: where }),
                el('span', { class: 'fo-cat fo-q__status', text: status })),
            el('div', { class: 'fo-quote-block', text: item.excerpt }),
            item.appeal ? el('div', { class: 'fo-appeal' }, el('b', {}, icon('reply'), el('span', { text: t('forum.rev.appealOf', { pseudo: item.author.pseudo }) })), el('span', { text: item.appeal })) : null,
            item.kind === 'duplicate' ? el('button', { class: 'fo-found', type: 'button', onclick: () => openTopic(item.target) }, icon('layers'),
                el('span', { text: t('forum.rev.sameAs', { title: item.target_title }) })) : null,
            meter,
            el('div', { class: 'fo-acts' }, actions, act('', null, t('forum.rev.dontKnow'), 'skip'),
                el('button', { class: 'fo-link', type: 'button', onclick: (e) => votersPopover(e.currentTarget, item.post), text: t('forum.rev.who') })));
    }

    async function renderReview() {
        const data = await api.forumReview();
        setReviewCount(data.items.length);
        const kinds = { all: () => true, reported: (i) => i.kind === 'reported', appealed: (i) => i.kind === 'appealed', moved: (i) => i.kind === 'duplicate' || i.kind === 'category' };
        const count = (k) => data.items.filter(kinds[k]).length;
        const chips = el('div', { class: 'fo-cats' }, Object.keys(kinds).map((k) => el('button', {
            class: 'chip', type: 'button', 'aria-pressed': String(state.reviewFilter === k),
            onclick: () => { state.reviewFilter = k; render(); },
            text: `${t(`forum.rev.filter.${k}`)} · ${count(k)}`,
        })));
        const items = data.items.filter(kinds[state.reviewFilter] ?? kinds.all);
        let content;
        if (!data.eligible) content = el('p', { class: 'fo-empty muted', text: t('forum.rev.notYet', { level: t(`trust.level.${data.level}`) }) });
        else if (!items.length) content = el('p', { class: 'fo-empty muted', text: t('forum.rev.empty') });
        else content = el('div', {}, items.map(reviewItem));
        const main = el('div', { class: 'fo-main card' },
            el('div', { class: 'fo-thead' }, el('h2', {}, icon('users'), el('span', { text: t('forum.tab.review') })),
                el('p', { class: 'muted fo-small', text: t('forum.rev.intro') }), data.eligible ? chips : null),
            content);
        const sc = data.score;
        const how = [['check-circle', 'ok'], ['reply', 'appeal'], ['alert', 'cost'], ['users', 'who']];
        const side = el('aside', { class: 'fo-side card' },
            el('h2', { text: t('forum.rev.yours') }),
            el('div', { class: 'fo-score' },
                el('div', {}, el('strong', { text: num(sc.given) }), el('span', { text: t('forum.rev.given') })),
                el('div', {}, el('strong', { text: num(sc.agreed) }), el('span', { text: t('forum.rev.agreed') })),
                el('div', {}, el('strong', { text: `× ${num(sc.factor)}` }), el('span', { text: t('forum.rev.factor') }))),
            el('ul', { class: 'fo-how' }, how.map(([ic, k]) => el('li', {},
                el('span', { class: 'ic' }, icon(ic)),
                el('div', {}, el('b', { text: t(`forum.rev.how.${k}`) }), el('span', { text: t(`forum.rev.how.${k}Text`) }))))));
        return el('div', { class: 'fo-grid' }, main, side);
    }

    // ---- Community log ----------------------------------------------

    const LOG_LOOK = {
        folded: ['r', 'layers'], restored: ['g', 'check-circle'], duplicate: ['b', 'layers'],
        moved: ['b', 'folder'], blurred: ['y', 'alert'], offtopic: ['y', 'layers'], doubtful: ['r', 'block'],
    };

    function logTitle(e) {
        const who = e.author.pseudo;
        const what = e.is_topic ? 'topic' : 'post';
        switch (e.kind) {
        case 'folded': return t(`forum.log.folded.${what}`, { who, why: reasonLabel(e.reason) });
        case 'restored': return t(`forum.log.restored.${what}`, { who });
        case 'duplicate': return t('forum.log.duplicate', { who });
        case 'moved': return t('forum.log.moved', { title: e.topic_title });
        case 'blurred': return t('forum.log.blurred', { who, why: reasonLabel(e.reason) });
        case 'offtopic': return t('forum.log.offtopic', { who });
        default: return t('forum.log.doubtful', { who });
        }
    }

    function logDetail(e) {
        const quote = e.excerpt ? `« ${e.excerpt.slice(0, 90)}${e.excerpt.length > 90 ? '…' : ''} »` : '';
        const where = e.topic_title && !e.is_topic ? t('forum.log.in', { title: e.topic_title }) : '';
        const people = t('forum.log.people', { n: e.people, weight: num(e.weight) });
        switch (e.kind) {
        case 'restored': return t('forum.log.restoredText', { weight: num(e.weight), ok: e.ok_people, okWeight: num(e.ok_weight) });
        case 'duplicate': return `« ${e.topic_title} » → « ${e.detail} » · ${people}`;
        case 'moved': {
            const [from, to] = (e.detail ?? '').split('>');
            return `${t(`forum.cat.${from}`)} → ${t(`forum.cat.${to}`)} · ${people}`;
        }
        case 'doubtful': {
            const p = e.penalty ?? {};
            const why = ['junk', 'burst', 'masked_topics', 'blocked'].filter((k) => p[k]).map((k) => t(`forum.lim.${k === 'masked_topics' ? 'masked' : k}`));
            return `${why.join(' · ')}. ${t('forum.log.fades')}`;
        }
        default: return [quote, people, where].filter(Boolean).join(' · ');
        }
    }

    function ago(secs) {
        const d = Math.max(0, Math.floor(Date.now() / 1000) - secs);
        if (d < 3600) return t('forum.log.minAgo', { n: Math.max(1, Math.round(d / 60)) });
        if (d < 86400) return t('forum.log.hoursAgo', { n: Math.round(d / 3600) });
        if (d < 2 * 86400) return t('forum.log.yesterday');
        return t('forum.log.daysAgo', { n: Math.round(d / 86400) });
    }

    async function journalPage() {
        const log = await api.forumJournal();
        const groups = { all: () => true, folded: (e) => e.kind === 'folded', restored: (e) => e.kind === 'restored', duplicate: (e) => e.kind === 'duplicate', moved: (e) => e.kind === 'moved', blurred: (e) => e.kind === 'blurred' || e.kind === 'offtopic' };
        const chips = el('div', { class: 'fo-cats' }, Object.keys(groups).map((k) => el('button', {
            class: 'chip', type: 'button', 'aria-pressed': String(state.logFilter === k),
            onclick: () => { state.logFilter = k; render(); },
            text: k === 'all' ? t('forum.log.filter.all') : `${t(`forum.log.filter.${k}`)} · ${log.filter(groups[k]).length}`,
        })));
        const shown = log.filter(groups[state.logFilter] ?? groups.all);
        return [el('section', { class: 'fo-sec card' },
            el('h2', {}, icon('info'), el('span', { text: t('forum.log.title') })),
            el('p', { text: t('forum.log.intro') }),
            chips,
            shown.length ? el('div', {}, shown.map((e) => {
                const [tone, ic] = LOG_LOOK[e.kind] ?? ['b', 'info'];
                return el('div', { class: 'fo-log' },
                    el('span', { class: `ic ${tone}` }, icon(ic)),
                    el('div', {},
                        e.topic ? el('button', { class: 'fo-link fo-log__title', type: 'button', onclick: () => openTopic(e.topic), text: logTitle(e) }) : el('b', { text: logTitle(e) }),
                        el('small', { text: logDetail(e) }),
                        e.post && e.kind !== 'doubtful' ? el('button', { class: 'fo-link fo-small', type: 'button', onclick: (ev) => votersPopover(ev.currentTarget, e.post), text: t('forum.rev.who') }) : null),
                    el('time', { text: ago(e.at) }));
            })) : el('p', { class: 'muted fo-small', text: t('forum.log.empty') }),
            el('div', { class: 'fo-info' }, icon('info'), el('span', { text: t('forum.log.note') })))];
    }

    // ---- My moderation ----------------------------------------------

    async function save(prefs) {
        try {
            await api.forumModerationSave(prefs);
            toast(t('forum.mod.saved'), 'success');
        } catch (err) { toast(errorMessage(err), 'error'); }
        render();
    }

    async function filterPage() {
        const [data, mutes] = await Promise.all([api.forumModeration(), WEB ? [] : api.chatMutes().catch(() => [])]);
        const prefs = data.prefs;
        const seg = el('div', { class: 'fo-seg', role: 'radiogroup' }, ['follow', 'strict', 'all'].map((c) => {
            const input = el('input', { type: 'radio', name: 'forum-community', value: c, checked: prefs.community === c });
            input.addEventListener('change', () => save({ ...prefs, community: c }));
            return el('label', { class: prefs.community === c ? 'on' : null },
                el('b', {}, input, el('span', { text: t(`forum.mod.${c}`) })), el('small', { text: t(`forum.mod.${c}Text`) }));
        }));
        const people = data.blocked.length
            ? el('div', { class: 'fo-rows' }, data.blocked.map((p) => el('div', { class: 'fo-row' }, avatar(p.pseudo),
                el('div', { class: 'grow' }, el('span', { text: p.pseudo }), el('small', { text: t('forum.mod.posts', { n: p.posts }) })),
                el('button', { class: 'btn btn--ghost btn--sm', type: 'button', disabled: !canWrite(), text: t('forum.mod.unblock'), onclick: async () => {
                    try {
                        await api.forumBlock(p.key, p.pseudo, false);
                        toast(t('forum.unblocked', { pseudo: p.pseudo }), 'success');
                        render();
                    } catch (err) { toast(errorMessage(err), 'error'); }
                } }))))
            : el('p', { class: 'muted fo-small', text: t('forum.mod.noPeople') });
        const word = el('input', { class: 'input', maxlength: '40', placeholder: t('forum.mod.addWord'), 'aria-label': t('forum.mod.addWord') });
        const addWord = () => {
            const w = word.value.trim().toLowerCase();
            if (w && !prefs.words.includes(w)) save({ ...prefs, words: [...prefs.words, w] });
        };
        word.addEventListener('keydown', (e) => { if (e.key === 'Enter') { e.preventDefault(); addWord(); } });
        const toggle = (key, label) => {
            const input = el('input', { type: 'checkbox', checked: prefs[key] });
            input.addEventListener('change', () => save({ ...prefs, [key]: input.checked }));
            return el('label', { class: 'switch fo-switch' }, el('span', { text: label }), input);
        };
        const muted = mutes.length
            ? el('div', { class: 'fo-rows' }, mutes.map((m) => el('div', { class: 'fo-row' }, avatar(m.pseudo),
                el('div', { class: 'grow' }, el('span', { text: m.pseudo || m.user.slice(0, 8) }), el('small', { text: muteLeft(m) })),
                muteTags(m),
                el('button', { class: 'btn btn--ghost btn--sm', type: 'button', text: t('mute.lift'), onclick: async () => {
                    try {
                        await api.chatUnmute(m.user);
                        toast(t('mute.lifted', { pseudo: m.pseudo }), 'success');
                        render();
                    } catch (err) { toast(errorMessage(err), 'error'); }
                } }))))
            : el('p', { class: 'muted fo-small', text: t('mute.none') });
        const links = el('div', { class: 'fo-seg', role: 'radiogroup' }, ['normal', 'nolink', 'fold'].map((k) => {
            const input = el('input', { type: 'radio', name: 'forum-links', value: k, checked: prefs.links === k });
            input.addEventListener('change', () => save({ ...prefs, links: k }));
            return el('label', { class: prefs.links === k ? 'on' : null },
                el('b', {}, input, el('span', { text: t(`forum.mod.links.${k}`) })), el('small', { text: t(`forum.mod.links.${k}Text`) }));
        }));
        const severity = el('div', { class: 'fo-table' }, CATEGORIES.map((c) => {
            const current = prefs.by_category?.[c] ?? 'follow';
            return el('div', {},
                el('b', { text: t(`forum.cat.${c}`) }),
                el('small', { text: t(`forum.mod.sev.${c}`) }),
                el('div', { class: 'fo-sel', role: 'radiogroup', 'aria-label': t(`forum.cat.${c}`) }, ['follow', 'strict', 'all'].map((v) => el('button', {
                    type: 'button', class: current === v ? 'on' : null, 'aria-pressed': String(current === v),
                    onclick: () => {
                        const by = { ...(prefs.by_category ?? {}) };
                        if (v === 'follow') delete by[c]; else by[c] = v;
                        save({ ...prefs, by_category: by });
                    },
                    text: t(`forum.mod.sev.${v}`),
                }))));
        }));
        return [
            el('section', { class: 'fo-sec card' },
                el('h2', {}, icon('users'), el('span', { text: t('forum.mod.community') })),
                el('p', { text: t('forum.mod.communityText') }), seg),
            el('section', { class: 'fo-sec card' },
                el('h2', {}, icon('block'), el('span', { text: t('forum.mod.people') })),
                el('p', { text: t('forum.mod.peopleText') }), people),
            WEB ? null : el('section', { class: 'fo-sec card' },
                el('h2', {}, icon('clock'), el('span', { text: t('mute.listTitle') })),
                el('p', { text: t('mute.listText') }), muted),
            el('section', { class: 'fo-sec card' },
                el('h2', {}, icon('globe'), el('span', { text: t('forum.mod.links') })),
                el('p', { text: t('forum.mod.linksText') }), links),
            el('section', { class: 'fo-sec card' },
                el('h2', {}, icon('alert'), el('span', { text: t('forum.mod.blur') })),
                toggle('blur_spoiler', t('forum.mod.blurSpoiler')),
                toggle('blur_sensitive', t('forum.mod.blurSensitive'))),
            el('section', { class: 'fo-sec card' },
                el('h2', {}, icon('filter'), el('span', { text: t('forum.mod.severity') })),
                el('p', { text: t('forum.mod.severityText') }), severity),
            el('section', { class: 'fo-sec card' },
                el('h2', {}, icon('filter'), el('span', { text: t('forum.mod.words') })),
                el('p', { text: t('forum.mod.wordsText') }),
                el('div', { class: 'fo-chips' }, prefs.words.map((w) => el('span', { class: 'fo-chip' }, el('span', { text: w }),
                    el('button', { class: 'icon-btn icon-btn--sm', type: 'button', title: t('forum.mod.remove'), 'aria-label': t('forum.mod.remove'),
                        onclick: () => save({ ...prefs, words: prefs.words.filter((x) => x !== w) }) }, icon('close'))))),
                el('div', { class: 'fo-add' }, word, el('button', { class: 'btn btn--ghost', type: 'button', onclick: addWord, text: t('forum.mod.add') }))),
            el('section', { class: 'fo-sec card' },
                el('h2', {}, icon('shield'), el('span', { text: t('forum.mod.trust') })),
                toggle('fold_doubtful', t('forum.mod.doubtful')),
                toggle('fold_young', t('forum.mod.young'))),
        ];
    }

    function publishMine(mine, blocked) {
        const name = el('input', { class: 'input', maxlength: '60', value: mine?.name ?? '' });
        const about = el('textarea', { class: 'input', rows: '3', maxlength: '300' });
        about.value = mine?.about ?? '';
        const go = el('button', { class: 'btn btn--primary', type: 'button', text: t('forum.mod.publish') });
        const dialog = modal(t('forum.mod.myList'), [
            el('p', { class: 'muted', text: t('forum.mod.myListText') }),
            el('label', { class: 'field' }, el('span', { class: 'field__label', text: t('forum.mod.listName') }), name),
            el('label', { class: 'field' }, el('span', { class: 'field__label', text: t('forum.mod.listAbout') }), about),
        ], [el('button', { class: 'btn btn--ghost', type: 'button', onclick: () => dialog.close(), text: t('forum.cancel') }), go]);
        go.addEventListener('click', async () => {
            if (!name.value.trim()) { name.focus(); return; }
            setLoading(go, true);
            try {
                const reports = await api.forumReports();
                await api.forumListPublish(name.value.trim(), about.value.trim(), reports.map((r) => r.post), blocked.map((b) => b.key));
                dialog.close();
                toast(t('forum.mod.published'), 'success');
                render();
            } catch (err) {
                toast(errorMessage(err), 'error');
                setLoading(go, false);
            }
        });
    }

    async function listsPage() {
        const [data, moderation] = await Promise.all([api.forumLists(), api.forumModeration()]);
        setFollowed(moderation.prefs.followed);
        const others = data.lists.filter((l) => !l.mine);
        const cards = others.length
            ? others.map((l) => el('div', { class: `fo-list-card${l.followed ? ' fo-list-card--on' : ''}` },
                el('span', { class: 'fo-list-card__ic' }, icon('bookmark')),
                el('div', {},
                    el('h3', {}, el('span', { text: l.name }), el('span', { class: 'muted fo-small', text: `${t('forum.by')} ${l.author.pseudo}` }), trustChip(l.author.level, { short: true })),
                    l.about ? el('p', { text: l.about }) : null,
                    el('div', { class: 'fo-stats' },
                        el('span', { text: t('forum.mod.listStats', { posts: l.posts, authors: l.authors }) }),
                        el('span', { text: t('forum.mod.listFolding', { n: l.folding }) }),
                        el('span', { text: t('forum.mod.updated', { date: formatDate(l.updated_at) }) }))),
                el('button', {
                    class: `btn ${l.followed ? 'btn--ghost' : 'btn--primary'} btn--sm`, type: 'button',
                    text: l.followed ? t('forum.mod.unfollowList') : t('forum.mod.followList'),
                    onclick: async () => {
                        try { await api.forumFollow(l.author.key, !l.followed); } catch (err) { toast(errorMessage(err), 'error'); }
                        render();
                    },
                })))
            : [el('p', { class: 'muted fo-small', text: t('forum.mod.noLists') })];
        const mine = data.mine;
        return [
            el('section', { class: 'fo-sec card' },
                el('h2', {}, icon('bookmark'), el('span', { text: t('forum.mod.lists') })),
                el('div', { class: 'fo-info' }, icon('info'), el('span', { text: t('forum.mod.listsText') })),
                el('div', {}, cards)),
            canWrite() ? el('div', { class: 'fo-mine' }, icon('upload'),
                el('div', { class: 'grow' },
                    el('span', { text: mine ? t('forum.mod.yourList', { name: mine.name }) : t('forum.mod.myList') }),
                    el('small', { text: mine ? t('forum.mod.myListDone', { posts: mine.posts.length, authors: mine.authors.length }) : t('forum.mod.myListText') })),
                el('button', { class: 'btn btn--ghost btn--sm', type: 'button', text: t('forum.mod.publish'), onclick: () => publishMine(mine, moderation.blocked) })) : null,
        ];
    }

    async function reportsPage() {
        const reports = await api.forumReports();
        return [el('section', { class: 'fo-sec card' },
            el('h2', {}, icon('alert'), el('span', { text: t('forum.mod.reports') })),
            reports.length ? el('div', { class: 'fo-rows' }, reports.map((r) => el('div', { class: 'fo-row' },
                el('div', { class: 'grow' },
                    el('button', { class: 'fo-link fo-excerpt', type: 'button', onclick: () => openTopic(r.topic), text: r.excerpt }),
                    el('small', { text: `${reasonLabel(r.reason)} · ${formatDate(r.at)} · ${r.folded ? t('forum.mod.reportFolded') : t('forum.mod.reportWaiting')}` })),
                canWrite() ? el('button', { class: 'btn btn--ghost btn--sm', type: 'button', text: t('forum.withdraw'), onclick: () => withdrawReport({ id: r.post }) }) : null)))
                : el('p', { class: 'muted fo-small', text: t('forum.mod.noReports') }))];
    }

    async function renderModeration() {
        const pages = [['filter', 'filter', filterPage], ['lists', 'bookmark', listsPage], ['reports', 'alert', reportsPage], ['journal', 'info', journalPage]];
        const current = pages.find(([k]) => k === state.modPage) ?? pages[0];
        const nav = el('nav', { class: 'fo-mod__nav' }, pages.map(([k, ic]) => el('button', {
            type: 'button', 'aria-current': String(k === current[0]),
            onclick: () => { state.modPage = k; render(); },
        }, icon(ic), el('span', { text: t(`forum.mod.${k}`) }))));
        return el('div', { class: 'fo-mod' }, nav, el('div', { class: 'fo-mod__body' }, await current[2]()));
    }

    return {
        /** The page is shown: fresh topics. */
        shown() {
            render();
            if (!WEB && state.tab !== 'review') api.forumReview().then((r) => setReviewCount(r.items.length)).catch(() => {});
        },
    };
}
