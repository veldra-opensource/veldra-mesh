/**
 * Fake service of the browser preview: Community › Forum (#230). A few
 * topics, a thread with nested replies, "Useful" marks, one topic folded by
 * the community and one reply folded by the filter of this PC.
 */
const now = () => Math.floor(Date.now() / 1000);
const H = 3600;
const key = (c) => c.repeat(64).slice(0, 64);
const id = (c) => c.repeat(32).slice(0, 32);
const ME = key('e');
const author = (k, pseudo, level) => ({ key: key(k), pseudo, level });
const NADIA = author('a', 'nadia', 'tres_fiable');
const THEO = author('b', 'theo_42', 'fiable');
const LUCIE = author('c', 'lucie', 'neutre');
const SAM = author('d', 'sam', 'nouveau');
const SPAM = author('f', 'promo_vpn', 'douteux');
const YOU = { key: ME, pseudo: 'moi', level: 'neutre' };

let prefs = { community: 'follow', words: ['crypto'], fold_doubtful: true, fold_young: false, followed: [key('a')], links: 'nolink', blur_spoiler: true, blur_sensitive: true, by_category: { talk: 'strict' } };
let blocked = [{ key: key('9'), pseudo: 'troll_88', posts: 4, public: true }];
const oks = new Set();
const tools = { solved: null, slow: null, closed: null };
const authorFolds = new Map();
let skipped = new Set();
const useful = new Map([[id('2'), new Set(['nadia', 'lucie', 'sam'])], [id('3'), new Set(['theo_42'])]]);
const reported = new Map([[id('7'), 'spam']]);

const topics = [
    { id: id('1'), title: 'Torrent bloqué à 99 % : que faire ?', category: 'help', author: SAM, sent_at: now() - 5 * H, replies: 5, last_at: now() - 20 * 60, last_pseudo: 'nadia', mine: false, reports: 0 },
    { id: id('4'), title: 'Idée : un mode « lecture seule » pour le relais', category: 'veldra', author: THEO, sent_at: now() - 30 * H, replies: 2, last_at: now() - 8 * H, last_pseudo: 'lucie', mine: false, reports: 0 },
    { id: id('5'), title: 'Cherche la VO sous-titrée de Sintel', category: 'requests', author: LUCIE, sent_at: now() - 50 * H, replies: 0, last_at: now() - 50 * H, last_pseudo: 'lucie', mine: false, reports: 1 },
    { id: id('6'), title: 'Vos réglages pour une petite connexion ?', category: 'talk', author: NADIA, sent_at: now() - 80 * H, replies: 3, last_at: now() - 26 * H, last_pseudo: 'theo_42', mine: false, reports: 0 },
];
const folded = [
    { id: id('7'), title: 'VPN GRATUIT À VIE !!! cliquez ici', category: 'talk', author: SPAM, sent_at: now() - 3 * H, replies: 0, last_at: now() - 3 * H, last_pseudo: 'promo_vpn', mine: false, reports: 4, fold: { by: 'community', why: 'spam', people: 4, weight: 5.5 } },
];

const post = (p) => ({
    parent: null, parent_pseudo: null, nested: false, is_topic: false, best: false, reports: 0,
    reported_mine: false, mine: false, fold: null, links: true, solved: tools.solved === p.id, ok_mine: oks.has(p.id), ...p,
    useful: useful.get(p.id)?.size ?? 0, useful_mine: useful.get(p.id)?.has('moi') ?? false,
});
const thread = () => [
    post({ id: id('1'), is_topic: true, author: SAM, sent_at: now() - 5 * H, text: "Mon torrent reste à 99 % depuis hier soir. Il reste un seul morceau et plus aucune source. J'ai déjà relancé Veldra. Une idée ?" }),
    post({ id: id('2'), author: NADIA, sent_at: now() - 4 * H, best: true, text: "Clic droit › « Vérifier les fichiers ». Souvent c'est le dernier morceau qui est abîmé : il est retéléchargé tout de suite. Si personne ne l'a, demande aux Veldra connectés depuis la fiche (bouton « Qui le partage ? »)." }),
    post({ id: id('3'), parent: id('2'), parent_pseudo: 'nadia', nested: true, author: SAM, sent_at: now() - 3 * H, text: 'La vérification a marché, merci !' }),
    post({ id: id('8'), parent: id('3'), parent_pseudo: 'sam', nested: true, author: THEO, sent_at: now() - 2 * H, text: "Pense à le laisser en partage quelques jours, il n'y a presque plus de sources." }),
    post({ id: id('9'), parent: id('2'), parent_pseudo: 'nadia', nested: true, author: LUCIE, sent_at: now() - 90 * 60, text: "Même souci la semaine dernière, même solution." }),
    post({ id: id('a'), author: THEO, sent_at: now() - 20 * 60, text: 'Autre piste : vérifie que ton port est bien ouvert dans Réglages › Réseau. Le wiki en parle : https://example.org/wiki/port' , links: true }),
    post({ id: id('c'), author: LUCIE, sent_at: now() - 15 * 60, blur: 'spoiler', text: "Au passage, à la fin du film on apprend que le père du héros était l'inventeur de la machine." }),
    post({ id: id('d'), author: SAM, sent_at: now() - 10 * 60, sunk: true, text: "Quelqu'un a vu le match hier soir ?" }),
];
const threadFolded = () => [
    ...[...authorFolds].map(([pid, why]) => post({ id: pid, author: author('7', 'troll_88', 'neutre'), sent_at: now() - 50 * 60, text: 'Question idiote', fold: { by: 'author', why, people: 0, weight: 0 } })),
    post({ id: id('e'), mine: true, author: YOU, sent_at: now() - 40 * 60, appeal: '', text: "Relis le wiki avant de reposer la même question, c'est écrit en gros.", fold: { by: 'community', why: 'abuse', people: 3, weight: 3.5 } }),
    post({ id: id('b'), author: author('8', 'cryptoking', 'nouveau'), sent_at: now() - 60 * 60, text: 'Achetez du crypto ici…', fold: { by: 'filter', why: 'word', detail: 'crypto', people: 0, weight: 0 } }),
];
const me = () => ({ days: 2, level: 'neutre', used: 2, quota: 5, penalty: { notches: 0, junk: false, burst: false, masked_topics: false, blocked: false } });
const lists = () => [
    { author: NADIA, name: 'Anti-spam FR', about: 'Pubs, faux liens et comptes copiés repérés sur le forum francophone.', posts: 112, authors: 9, updated_at: now() - 26 * H, followed: prefs.followed.includes(key('a')), mine: false, folding: 38 },
    { author: THEO, name: 'Liens piégés', about: 'Seulement les liens vers des virus ou des pages d\'hameçonnage.', posts: 41, authors: 3, updated_at: now() - 72 * H, followed: prefs.followed.includes(key('b')), mine: false, folding: 6 },
];
const followed = () => lists().filter((l) => l.followed).map((l) => ({ author: l.author.key, name: l.name, size: l.posts + l.authors }));

const review = () => [
    { post: id('7'), topic: id('6'), topic_title: 'Quel VPN pour Veldra ?', category: 'talk', is_topic: false, author: author('f', 'promo_box', 'nouveau'), excerpt: 'Le meilleur VPN c\'est FastShield, −80 % avec mon code VELDRA80, lien en bio, offre limitée !!', kind: 'reported', reason: 'spam', people: 2, weight: 1.5, needed: 3, ok_weight: 0, overturn: 4 },
    { post: id('e'), topic: id('1'), topic_title: 'Sous-titres décalés', category: 'help', is_topic: false, author: author('2', 'marc_d', 'fiable'), excerpt: 'Franchement, relis le wiki avant de poser la même question pour la troisième fois.', kind: 'appealed', reason: 'abuse', people: 3, weight: 3.5, needed: 3, ok_weight: 2.5, overturn: 4, appeal: "Un peu sec, d'accord, mais ce n'est pas une insulte : je donnais la bonne page." },
    { post: id('5'), topic: id('5'), topic_title: 'Film bloqué à 99 %', category: 'talk', is_topic: true, author: author('3', 'jules', 'neutre'), excerpt: 'Film bloqué à 99 % · mon film reste à 99 % depuis ce matin', kind: 'duplicate', reason: `duplicate:${id('1')}`, people: 2, weight: 2, needed: 3, ok_weight: 0, overturn: 4, target: id('1'), target_title: 'Torrent bloqué à 99 % : que faire ?' },
];
const journal = () => [
    { kind: 'folded', post: id('7'), topic: id('6'), topic_title: 'Quel VPN pour Veldra ?', is_topic: false, author: author('f', 'promo_box', 'nouveau'), excerpt: 'Le meilleur VPN c\'est FastShield, −80 %…', reason: 'spam', people: 4, weight: 4.25, ok_people: 0, ok_weight: 0, at: now() - 12 * 60 },
    { kind: 'restored', post: id('e'), topic: id('1'), topic_title: 'Sous-titres décalés', is_topic: false, author: author('2', 'marc_d', 'fiable'), excerpt: 'Franchement, relis le wiki…', reason: 'abuse', people: 3, weight: 3.5, ok_people: 5, ok_weight: 4.5, at: now() - 2 * H },
    { kind: 'duplicate', post: id('5'), topic: id('5'), topic_title: 'Film bloqué à 99 %', is_topic: true, author: author('3', 'jules', 'neutre'), excerpt: '', people: 3, weight: 3, ok_people: 0, ok_weight: 0, detail: 'Torrent bloqué à 99 % : que faire ?', at: now() - 5 * H },
    { kind: 'blurred', post: id('c'), topic: id('1'), topic_title: 'Le son se décale sur mes films MKV', is_topic: false, author: author('4', 'kaeso', 'neutre'), excerpt: 'À la fin du film…', reason: 'spoiler', people: 3, weight: 3, ok_people: 0, ok_weight: 0, at: now() - 26 * H },
    { kind: 'moved', post: id('6'), topic: id('6'), topic_title: 'Ma box et le port', is_topic: true, author: author('5', 'rico', 'neutre'), excerpt: '', people: 3, weight: 3, ok_people: 0, ok_weight: 0, detail: 'talk>help', at: now() - 30 * H },
    { kind: 'doubtful', author: author('6', 'promo_vpn_77', 'douteux'), is_topic: false, people: 0, weight: 0, ok_people: 0, ok_weight: 0, penalty: { notches: 2, junk: false, burst: true, masked_topics: true, blocked: true }, at: now() - 50 * H },
];

export const forumCommands = {
    forum_topics: ({ category }) => ({
        topics: topics.filter((tp) => !category || tp.category === category),
        folded: folded.filter((tp) => !category || tp.category === category),
        me: me(),
        followed: followed(),
    }),
    forum_topic: ({ id: wanted }) => {
        const tp = [...topics, ...folded].find((x) => x.id === wanted) ?? topics[0];
        const posts = thread();
        posts[0] = { ...posts[0], id: tp.id, author: tp.author };
        const mine = tp.mine || wanted === id('1');
        const topic = { ...tp, mine, solved: !!tools.solved, slow: tools.slow, closed: !!tools.closed };
        return {
            topic, posts: wanted === id('1') ? posts : [posts[0]], folded: wanted === id('1') ? threadFolded() : [], me: me(),
            tools: mine ? { ...tools, folds_ignored: false } : null, wait: 0,
        };
    },
    forum_post: ({ post: p }) => {
        const created = { id: id(String(topics.length % 10)), ...p };
        if (!p.topic) topics.unshift({ id: created.id, title: p.title, category: p.category, author: YOU, sent_at: now(), replies: 0, last_at: now(), last_pseudo: 'moi', mine: true, reports: 0 });
        return created;
    },
    forum_useful: ({ post: p, on }) => {
        const set = useful.get(p) ?? new Set();
        if (on) set.add('moi'); else set.delete('moi');
        useful.set(p, set);
        return {};
    },
    forum_useful_people: ({ post: p }) => [...(useful.get(p) ?? [])],
    forum_report: ({ post: p, reason, on }) => { if (on) reported.set(p, reason); else reported.delete(p); return {}; },
    forum_block: ({ user, pseudo, on }) => {
        blocked = blocked.filter((b) => b.key !== user);
        if (on) blocked.push({ key: user, pseudo, posts: 1 });
        return {};
    },
    forum_moderation: () => ({ prefs, blocked, young_days: 3, new_days: 7 }),
    forum_moderation_save: ({ prefs: next }) => { prefs = { ...next, followed: prefs.followed }; return prefs; },
    forum_lists: () => ({ lists: lists(), mine: null }),
    forum_follow: ({ author: a, on }) => {
        prefs.followed = prefs.followed.filter((k) => k !== a);
        if (on) prefs.followed.push(a);
        return prefs;
    },
    forum_list_publish: () => ({}),
    forum_ok: ({ post: p, on }) => { if (on) oks.add(p); else oks.delete(p); return {}; },
    forum_appeal: () => ({}),
    forum_tool: ({ kind, target, reason, on }) => {
        if (kind === 'solved') tools.solved = on ? target : null;
        if (kind === 'slow') tools.slow = on ? Number(reason) : null;
        if (kind === 'closed') tools.closed = on ? now() : null;
        if (kind === 'author_fold') { if (on) authorFolds.set(target, reason); else authorFolds.delete(target); }
        return {};
    },
    forum_review: () => ({
        eligible: true, level: 'fiable',
        items: review().filter((i) => !skipped.has(i.post) && !oks.has(i.post) && !reported.has(i.post)),
        score: { given: 23, agreed: 21, factor: 1 },
    }),
    forum_review_skip: ({ post: p }) => { skipped.add(p); return {}; },
    forum_journal: () => journal(),
    forum_voters: () => ({
        reports: [{ pseudo: 'nadia', level: 'tres_fiable', reason: 'spam', at: now() - H }, { pseudo: 'theo_42', level: 'fiable', reason: 'spam', at: now() - 2 * H }],
        ok: [{ pseudo: 'lucie', level: 'neutre', reason: '', at: now() - H }],
    }),
    forum_open_link: () => null,
    forum_reports: () => [...reported].map(([p, reason]) => ({ post: p, topic: p, excerpt: 'VPN GRATUIT À VIE !!! cliquez ici', reason, at: now() - 2 * H, folded: true })),
};
