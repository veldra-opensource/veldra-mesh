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
 *  - My moderation: my filter, followed lists, my reports.
 */
import { api, WEB } from './api.js';
import { locale, t } from './i18n.js';
import { el, errorMessage, formatDate, icon, setLoading, toast } from './ui.js';
import { trustChip } from './trust.js';

const CATEGORIES = ['help', 'requests', 'veldra', 'talk'];
const REASONS = ['spam', 'abuse', 'scam', 'illegal'];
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
const reasonLabel = (why) => (REASONS.includes(why) ? t(`forum.reason.${why}`) : why);

/** Why something is folded on this PC, in words. */
function foldText(fold) {
    if (fold.by === 'community') {
        return t('forum.fold.community', { why: reasonLabel(fold.why), people: fold.people, weight: num(fold.weight) });
    }
    if (fold.by === 'list') return t('forum.fold.list', { why: fold.why });
    return t(`forum.fold.${fold.why}`, { detail: fold.detail ?? '' });
}

function foldLine(fold, onShow) {
    const tone = { community: 'c', list: 'l', filter: 'f' }[fold.by] ?? 'f';
    return el('div', { class: `fo-folded fo-folded--${tone}` },
        icon(fold.by === 'community' ? 'alert' : fold.by === 'list' ? 'bookmark' : 'block'),
        el('span', { text: foldText(fold) }),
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
    const state = {
        tab: 'topics', category: '', topic: null, sort: 'thread', replyTo: null,
        modPage: 'filter', me: null, showFolded: false, revealed: new Set(),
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
                        foldLine(topic.fold, () => openTopic(topic.id))))))) : null);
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

    function postNode(post, { child = false, target = false } = {}) {
        if (post.fold && !state.revealed.has(post.id)) {
            return el('li', { class: 'fo-msg fo-msg--folded' },
                foldLine(post.fold, () => { state.revealed.add(post.id); render(); }));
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
        const replyBtn = canWrite() ? el('button', { class: 'fo-reply-link', type: 'button', onclick: () => { state.replyTo = post; render(); } }, icon('reply'), el('span', { text: t('forum.reply') })) : null;
        let flag = null;
        if (!post.mine && canWrite()) {
            flag = post.reported_mine
                ? el('button', { class: 'btn btn--ghost btn--sm fo-flag', type: 'button', title: t('forum.withdraw'), onclick: () => withdrawReport(post) }, icon('alert', 'icon--sm'), el('span', { text: t('forum.reported') }))
                : el('button', { class: 'btn btn--ghost btn--sm', type: 'button', onclick: () => report(post) }, icon('alert', 'icon--sm'), el('span', { text: t('forum.report') }));
        }
        const meta = el('div', { class: 'fo-msg__meta' },
            el('b', { text: post.mine ? t('forum.mine') : post.author.pseudo }),
            trustChip(post.author.level, { short: true }),
            post.nested && post.parent_pseudo ? el('span', { class: 'fo-to' }, icon('reply'), el('span', { text: t('forum.to', { pseudo: post.parent_pseudo }) })) : null,
            el('time', { datetime: new Date(post.sent_at * 1000).toISOString(), text: when(post.sent_at) }),
            post.best ? el('span', { class: 'fo-best' }, icon('star'), el('span', { text: t('forum.best') })) : null);
        return el('li', { class: `fo-msg${target ? ' fo-msg--target' : ''}${child ? ' fo-msg--child' : ''}` },
            avatar(post.author.pseudo),
            el('div', { class: 'fo-msg__main' },
                meta,
                el('p', { class: 'fo-msg__text', text: post.text }),
                post.reports && !post.fold ? el('span', { class: 'fo-pending' }, icon('alert'), el('span', { text: t('forum.pending', { n: post.reports }) })) : null,
                el('div', { class: 'fo-bottom-row' }, useful, who, replyBtn)),
            el('div', { class: 'fo-msg__acts' }, flag));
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
        const [first, ...replies] = data.posts;
        const sortBar = el('div', { class: 'segmented', role: 'radiogroup', 'aria-label': t('forum.sort.thread') },
            SORTS.map((s) => {
                const input = el('input', { type: 'radio', name: 'forum-sort', value: s, checked: state.sort === s });
                input.addEventListener('change', () => { state.sort = s; render(); });
                return el('label', {}, input, el('span', { text: t(`forum.sort.${s}`) }));
            }));
        const head = el('div', { class: 'fo-thead' },
            el('button', { class: 'fo-back', type: 'button', onclick: () => { state.topic = null; render(); } }, icon('chevron'), el('span', { text: t('forum.back') })),
            el('h2', { text: topic.title }),
            el('div', { class: 'fo-topic__meta' },
                el('span', { class: 'fo-cat', text: t(`forum.cat.${topic.category}`) }),
                el('span', { text: `${num(topic.replies)} ${t('forum.replies')}` })));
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
        return el('div', { class: 'fo-grid' }, main, sidePanel({ me: data.me, followed: null }));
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

    function report(post) {
        const level = state.me?.level ?? 'nouveau';
        let reason = 'spam';
        const options = REASONS.map((r) => {
            const input = el('input', { type: 'radio', name: 'forum-reason', value: r, checked: r === reason });
            const label = el('label', { class: `fo-opt${r === reason ? ' fo-opt--on' : ''}` }, input,
                el('span', {}, el('b', { text: t(`forum.reason.${r}`) }), el('small', { text: t(`forum.reasonHelp.${r}`) })));
            input.addEventListener('change', () => {
                reason = r;
                label.parentElement.querySelectorAll('.fo-opt').forEach((o) => o.classList.toggle('fo-opt--on', o === label));
            });
            return label;
        });
        const block = el('input', { type: 'checkbox' });
        const send = el('button', { class: 'btn btn--danger', type: 'button' }, icon('alert', 'icon--sm'), el('span', { text: t('forum.rep.send') }));
        const dialog = modal(t('forum.rep.title'), [
            el('div', { class: 'fo-quote' }, el('b', { text: post.author.pseudo }), el('span', { text: post.text.slice(0, 280) })),
            el('p', { text: t('forum.rep.intro') }),
            el('div', { class: 'fo-reasons' }, options),
            el('div', { class: 'fo-weight' },
                el('div', { class: 'fo-weight__top' }, trustChip(level), el('span', { text: t('forum.rep.weight') }), el('strong', { text: num(WEIGHT[level] ?? 0) })),
                el('div', { class: 'fo-scale' }, LEVELS.map((l) => el('div', { class: l === level ? 'me' : null },
                    el('b', { text: num(WEIGHT[l]) }), el('span', { text: t(`trust.level.${l}`) })))),
                el('small', { class: 'muted', text: t('forum.rep.weightHelp') })),
            el('ul', { class: 'fo-rules' }, ['rule1', 'rule2', 'rule3'].map((k) => el('li', {}, icon('check-circle'), el('span', { text: t(`forum.rep.${k}`) })))),
            el('label', { class: 'check' }, block, el('span', { text: t('forum.rep.block', { pseudo: post.author.pseudo }) })),
        ], [el('button', { class: 'btn btn--ghost', type: 'button', onclick: () => dialog.close(), text: t('forum.cancel') }), send]);
        send.addEventListener('click', async () => {
            setLoading(send, true);
            try {
                await api.forumReport(post.id, reason, true);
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

    // ---- My moderation ----------------------------------------------

    async function save(prefs) {
        try {
            await api.forumModerationSave(prefs);
            toast(t('forum.mod.saved'), 'success');
        } catch (err) { toast(errorMessage(err), 'error'); }
        render();
    }

    async function filterPage() {
        const data = await api.forumModeration();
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
        return [
            el('section', { class: 'fo-sec card' },
                el('h2', {}, icon('users'), el('span', { text: t('forum.mod.community') })),
                el('p', { text: t('forum.mod.communityText') }), seg),
            el('section', { class: 'fo-sec card' },
                el('h2', {}, icon('block'), el('span', { text: t('forum.mod.people') })),
                el('p', { text: t('forum.mod.peopleText') }), people),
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
        const pages = [['filter', 'filter', filterPage], ['lists', 'bookmark', listsPage], ['reports', 'alert', reportsPage]];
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
        },
    };
}
