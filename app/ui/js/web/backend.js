/**
 * Web page of a Docker or NAS server: the same interface as
 * the app, but each command goes through the relay's web server
 * (same address, port 47821), which relays it to its service.
 *
 * Sign-in: the server's account (created on this page at the first start,
 * or the app's account, picked up automatically by the server). The
 * password does not leave this browser: it is used to compute a proof for
 * the challenge drawn by the server; when the server must receive a
 * password (new password, backup), it goes sealed for the server's key
 * (`seal.js`).
 *
 * The app's commands that have a meaning on a server go through its
 * service (`/v1/…`), through the page itself (`/web/…`: the account's
 * signature for the chat and messages, "This server", files). What only
 * concerns a PC (its windows, its keychain, its VPN…) answers "not
 * available on the web page"; file pickers become an explorer of the
 * server's folders or a file sent by the browser.
 */
import { fromHex, hex, hmac, pbkdf2, utf8 } from './pbkdf2.js';
import { sealJson } from './seal.js';
import { chooseFiles, pickServerFolder, readFile, saveFile } from './files.js';

const UNAVAILABLE = 'Pas disponible sur la page web du serveur : utilisez l\'application.';
const PREFS_KEY = 'veldra.web.interface';
const enc = encodeURIComponent;
/** Addresses Settings › About may open (as `system::is_project_link` in the app). */
const PROJECT_LINKS = [
    'https://github.com/veldra-opensource/veldra-mesh',
    'https://github.com/users/Veldra-opensource/projects/1',
    'https://git.veldra.cc/veldra-opensource/veldra-mesh',
];
let server = { compte: null, connecte: false, nom: '', mode: 'relie', cle: '' };

async function http(method, path, body) {
    const resp = await fetch(path, {
        method,
        credentials: 'same-origin',
        headers: body === undefined ? {} : { 'Content-Type': 'application/json' },
        body: body === undefined ? undefined : JSON.stringify(body),
    });
    const text = await resp.text();
    let value = null;
    try {
        value = text ? JSON.parse(text) : null;
    } catch {
        value = text;
    }
    // Session expired during use (not the calls made before sign-in).
    if (resp.status === 401 && path.startsWith('/v1/') && server.connecte) {
        server.connecte = false;
        window.dispatchEvent(new CustomEvent('veldra:web-expired'));
    }
    if (!resp.ok) throw (value && value.error) || `Erreur ${resp.status}`;
    return value;
}

const get = (path) => http('GET', path);
const post = (path, body) => http('POST', path, body);
const put = (path, body) => http('PUT', path, body);
const del = (path) => http('DELETE', path);

/** The signed-in account's public key (the forum's "me"), asked once. */
let myKey = null;
async function me() {
    if (!myKey) myKey = (await get('/web/me')).public_key;
    if (!/^[0-9a-f]{64}$/i.test(myKey ?? '')) throw UNAVAILABLE;
    return myKey;
}

/** The account's key, or "" when the server has none (reading only). */
const meOrNone = () => me().catch(() => '');

/** A forum signal, signed by the server with the account. */
const forumSignal = (kind, target, reason, on) => post('/web/me/forum/signal', { kind, target, reason: reason ?? '', on: !!on });

/** Links of forum posts that may open (as `forum::is_forum_link` in the app). */
const isForumLink = (url) => typeof url === 'string' && url.startsWith('https://')
    && url.length > 'https://'.length && url.length <= 2000 && /^[\x21-\x7e]+$/.test(url);

function session() {
    return server.connecte && server.compte ? { pseudo: server.compte.pseudo, fingerprint: server.compte.fingerprint } : null;
}

/** Body carrying secrets sealed for the server (passwords). */
function sealed(secrets, extra = {}) {
    return { ...extra, sealed: sealJson(server.cle, secrets) };
}

/** Interface language, for the chat room (as the app does). */
function locale() {
    return commands.interface_get()?.locale ?? 'en';
}

const torrentPath = (id, rest = '') => {
    if (!/^[0-9a-f]{40}$/i.test(id)) throw 'Torrent introuvable.';
    return `/v1/torrents/${id}/trackers${rest}`;
};

async function uploadTorrents(multiple) {
    const files = (await chooseFiles({ accept: '.torrent,application/x-bittorrent', multiple }))
        .filter((f) => f.name.toLowerCase().endsWith('.torrent'));
    const paths = [];
    for (const file of files) {
        const { path } = await post('/web/server/televerser', await readFile(file));
        paths.push(path);
    }
    return paths;
}

/** The server's folders (and files): `mode` and `start` as in `pickServerFolder`. */
const listFolder = (path, files) => {
    const query = [path ? `chemin=${enc(path)}` : '', files ? 'fichiers=1' : ''].filter(Boolean).join('&');
    return get(`/web/server/dossiers${query ? `?${query}` : ''}`);
};
const browseFolders = (options) => pickServerFolder(listFolder, options);

/** Where to get each API key (as `keyhelper.rs` in the app). */
const KEY_PAGES = {
    tmdb: 'https://www.themoviedb.org/settings/api',
    acoustid: 'https://acoustid.org/new-application',
    igdb: 'https://dev.twitch.tv/console/apps',
};

async function refresh() {
    server = await get('/web/etat');
    return server;
}

async function login({ pseudo, password, remember }) {
    const { salt, iterations, challenge } = await get('/web/defi');
    const key = await pbkdf2(utf8(password), fromHex(salt), iterations);
    const proof = hex(hmac(key, utf8(challenge)));
    const reply = await post('/web/connexion', { pseudo, challenge, proof, remember: !!remember });
    // The page loaded before signing in: its sections asked the service
    // without a session and kept that refusal (Torznab showed "session
    // expired", #206). Start again with the session.
    location.reload();
    return reply;
}

/** Command → call to the server's service. */
const commands = {
    auth_state: async () => {
        await refresh();
        const profiles = server.compte ? [{ pseudo: server.compte.pseudo, fingerprint: server.compte.fingerprint }] : [];
        return { session: session(), profiles };
    },
    login,
    logout: async () => {
        myKey = null;
        await post('/web/deconnexion');
        await refresh();
        document.documentElement.dispatchEvent(new CustomEvent('veldra:web-shown'));
    },
    interface_get: () => {
        try {
            const saved = JSON.parse(localStorage.getItem(PREFS_KEY));
            if (saved) return saved;
        } catch { /* nothing saved */ }
        // First visit: browser language, without going through the region choice.
        const lang = (navigator.language || 'fr').slice(0, 2);
        return { continent: 'europe', locale: ['fr', 'en', 'es', 'de', 'it', 'pt'].includes(lang) ? lang : 'en' };
    },
    interface_set: ({ prefs }) => {
        try {
            localStorage.setItem(PREFS_KEY, JSON.stringify(prefs));
        } catch { /* storage unavailable */ }
        return prefs;
    },
    network_status: () => get('/v1/status'),
    notif_link_take: () => null,
    update_pending: () => ({ pending: false }),

    catalogue_search: ({ query }) => post('/v1/catalogue/search', query),
    catalogue_step: ({ id }) => get(`/v1/catalogue/etape/${enc(id)}`),
    catalogue_remote_search: ({ query }) => post('/v1/catalogue/recherche-distante', query),
    catalogue_listing: ({ id }) => get(`/v1/catalogue/fiche/${enc(id)}`),
    catalogue_copies: ({ id }) => get(`/v1/catalogue/fiche/${enc(id)}/copies`),
    catalogue_listing_recheck: ({ id, auto }) => post(`/v1/catalogue/fiche/${enc(id)}/sante`, { auto: !!auto }),
    catalogue_torrent: ({ hash }) => get(`/v1/catalogue/torrent/${enc(hash)}`),
    catalogue_image: ({ id }) => (/^[0-9a-f]{32}$/i.test(id) ? get(`/v1/catalogue/image/${id}`) : { image_hex: null }),
    catalogue_sources: () => get('/v1/catalogue/sources'),
    catalogue_import: ({ source }) => post('/v1/catalogue/import', source ? { source } : undefined),
    catalogue_enrich: ({ source }) => post('/v1/catalogue/enrich', { source: source ?? null }),
    catalogue_proposals: () => get('/v1/catalogue/proposals'),
    catalogue_masked: () => get('/v1/catalogue/masques'),
    catalogue_mask: ({ publisher, name }) => post('/v1/catalogue/masques', { publisher: publisher.toLowerCase(), name }),
    catalogue_unmask: ({ publisher }) => del(`/v1/catalogue/masques/${enc(publisher.toLowerCase())}`),
    publisher_profile: ({ publisher }) => get(`/v1/catalogue/publisher/${enc(publisher.toLowerCase())}`),
    publisher_listings: ({ publisher, offset, limit }) => post(`/v1/catalogue/publisher/${enc(publisher.toLowerCase())}/fiches`, { offset, limit }),
    publishers_reputation: ({ keys }) => post('/v1/catalogue/publishers/reputation', { keys }),
    channels_list: () => get('/v1/chaines'),
    channel_follow: ({ publisher, name }) => post('/v1/chaines', { publisher: publisher.toLowerCase(), name }),
    channel_unfollow: ({ publisher }) => del(`/v1/chaines/${enc(publisher.toLowerCase())}`),
    channel_notify: ({ publisher, on }) => post(`/v1/chaines/${enc(publisher.toLowerCase())}/prevenir`, { on }),
    channels_seen: ({ publisher }) => post('/v1/chaines/vues', { publisher: publisher ?? null }),
    stats: ({ days }) => get(`/v1/statistiques?jours=${Math.min(days, 400)}`),
    library_get: () => get('/v1/rangement'),
    library_set: ({ config }) => put('/v1/rangement', config),
    library_preview: ({ config }) => post('/v1/rangement/apercu', config),
    library_organize_all: () => post('/v1/rangement/ranger-tout'),
    library_test_server: () => post('/v1/rangement/serveur'),
    alerts_list: () => get('/v1/alertes'),
    alert_add: (a) => post('/v1/alertes', a),
    alert_update: ({ id, ...a }) => put(`/v1/alertes/${id}`, a),
    alert_remove: ({ id }) => del(`/v1/alertes/${id}`),
    alerts_seen: ({ id }) => post('/v1/alertes/vues', { id: id ?? null }),
    shares_list: () => get('/v1/shares'),
    shares_torrents: ({ path }) => post('/v1/shares/torrents', { path }),
    shares_torrent_private: ({ path }) => post('/v1/shares/torrent-prive', { path }),
    shares_folders: ({ path }) => post('/v1/shares/sous-dossiers', { path }),
    shares_analyse: ({ path, fresh }) => post('/v1/shares/analyse', { path, fresh }),
    shares_associate: ({ path, torrents }) => post('/v1/shares/associer', { path, torrents }),
    torrents_list: () => get('/v1/torrents'),
    torrents_health: () => get('/v1/torrents/etat'),
    torrent_add: ({ magnet }) => post('/v1/torrents', { magnet }),
    torrent_contents: ({ magnet, fiche }) => post('/v1/torrents/contenu', { magnet, fiche }),
    protection_status: () => get('/v1/protection'),
    torrent_action: ({ id, action }) => post(`/v1/torrents/${enc(id)}/${enc(action)}`),
    torrent_seed_time: ({ id, days, until }) => post(`/v1/torrents/${enc(id)}/duree`, { days, until }),
    torrent_files: ({ id }) => get(`/v1/torrents/${enc(id)}/fichiers`),
    torrent_detail: ({ id }) => get(`/v1/torrents/${enc(id)}/sante`),
    settings_get: () => get('/v1/settings'),
    settings_put: ({ settings }) => put('/v1/settings', settings),
    vpn_status: () => get('/v1/vpn'),
    service_restart: () => post('/v1/restart'),
    update_status: () => get('/v1/maj'),
    update_check: () => post('/v1/maj/verifier'),
    update_install: () => post('/v1/maj/installer'),
    update_set_source: ({ source }) => put('/v1/maj/source', { source }),
    update_set_auto: ({ auto }) => put('/v1/maj/source', { auto }),
    scan_status: () => get('/v1/scan'),
    rescan_status: () => get('/v1/catalogue/rescan'),
    rescan_start: () => post('/v1/catalogue/rescan', {}),
    rescan_cancel: () => post('/v1/catalogue/rescan/annuler'),
    calendar_month: ({ month, sources, country, language }) => get(`/v1/calendrier?mois=${enc(month)}&sources=${enc(sources)}&pays=${enc(country ?? '')}&langue=${enc(language ?? '')}`),
    calendar_save: ({ event }) => post('/v1/calendrier/evenements', event),
    calendar_delete: ({ id }) => del(`/v1/calendrier/evenements/${enc(id)}`),
    subtitles_search: ({ query, lang }) => post('/v1/sous-titres/recherche', { query, lang }),
    notifications: () => get('/v1/notifications'),
    notifications_read: () => post('/v1/notifications/lues'),
    notifications_remove: ({ id }) => (id == null ? del('/v1/notifications') : del(`/v1/notifications/${id}`)),
    follows_list: () => get('/v1/suivis'),
    goals_get: () => get('/v1/objectifs'),
    goals_set: ({ rules }) => put('/v1/objectifs', rules),
    duplicates: () => get('/v1/doublons'),
    wishes_list: () => get('/v1/demandes'),
    // The account: the server's own (standalone server), or the app's.
    account_info: async () => {
        const me = await get('/web/me').catch(() => null);
        // Linked to an app that has not handed its key over yet: none here.
        return { ...session(), public_key: me?.public_key || '—', remembered: false, web: true, mode: server.mode };
    },
    check_pseudo: ({ pseudo }) => post('/web/compte/verifier-pseudo', { pseudo }),
    rename_pseudo: async ({ newPseudo, password }) => {
        const reply = await post('/web/compte/pseudo', sealed({ current: password }, { pseudo: newPseudo }));
        await refresh();
        return { ...session(), pseudo: reply.pseudo, fingerprint: reply.fingerprint };
    },
    change_password: ({ current, newPassword }) => post('/web/compte/mot-de-passe', sealed({ current, password: newPassword })),
    backup_export: async ({ accountPassword, backupPassword, display }) => {
        const { name, data } = await post('/web/compte/sauvegarde', sealed({ current: accountPassword, password: backupPassword }, { display }));
        return saveFile(name, data);
    },

    // Chat and private messages, signed by the server with the account's key.
    messaging_heartbeat: ({ online }) => post('/web/me/presence', { online, locale: locale() }).catch(() => null),
    messaging_people: () => get('/v1/messagerie/annuaire'),
    mesh_relays: () => get('/v1/maillage/relais'),
    mesh_health: () => get('/v1/maillage/sante'),
    moderation_log: ({ days }) => get(`/v1/moderation?jours=${days}`),
    moderation_voices: ({ id }) => get(`/v1/moderation/fiche/${enc(id)}`),
    chat_messages: () => get(`/web/me/chat?locale=${enc(locale())}`),
    chat_send: ({ text, replyTo, attachment }) => post('/web/me/chat', { text, reply_to: replyTo ?? null, attachment: attachment ?? null, locale: locale() }),
    direct_messages: ({ after }) => get(`/web/me/direct?after=${Number(after) || 0}`),
    direct_send: ({ to, text, replyTo, attachment }) => post('/web/me/direct', { to, text, reply_to: replyTo ?? null, attachment: attachment ?? null }),
    direct_forget: ({ rows }) => http('DELETE', '/web/me/direct', { rows }),
    listing_chat: ({ id }) => get(`/web/me/listing-chat/${enc(id)}`),
    listing_chat_send: ({ id, text, replyTo }) => post(`/web/me/listing-chat/${enc(id)}`, { text, reply_to: replyTo ?? null }),
    chat_hidden: () => get('/v1/messagerie/masques'),
    // Temporary mutes: kept by the server, like the blocks.
    chat_mutes: () => get('/v1/messagerie/sourdines'),
    chat_mute: ({ user, pseudo, until, chat, direct, forum }) => post('/v1/messagerie/sourdines', { user, pseudo, until, chat, direct, forum }),
    chat_unmute: ({ user }) => del(`/v1/messagerie/sourdines/${enc(user)}`),
    chat_hide: ({ user, pseudo }) => post('/v1/messagerie/masques', { user, pseudo }),
    chat_unhide: ({ user }) => del(`/v1/messagerie/masques/${enc(user)}`),
    torrent_preview: ({ data }) => post('/v1/messagerie/torrent', { data }),
    creator_write: ({ text, images }) => post('/v1/createur/ecrire', { text, images }),
    creator_inbox: () => ({ creator: false, notes: [] }),

    // Listings: reviews, duplicates, series, goals, requests.
    listing_reviews: ({ id }) => get(`/v1/catalogue/fiche/${enc(id)}/avis`),
    listing_review_write: ({ id, rating, text, pseudo }) => post(`/v1/catalogue/fiche/${enc(id)}/avis`, { rating, text, pseudo }),
    listing_review_withdraw: ({ id }) => del(`/v1/catalogue/fiche/${enc(id)}/avis`),
    listing_bare_votes: ({ id }) => get(`/v1/catalogue/fiche/${enc(id)}/vide`),
    listing_bare_vote: ({ id, value, pseudo }) => post(`/v1/catalogue/fiche/${enc(id)}/vide`, { value, pseudo }),
    listing_removal: ({ id }) => get(`/v1/catalogue/fiche/${enc(id)}/suppression`),
    listing_removal_vote: ({ id, reason }) => post(`/v1/catalogue/fiche/${enc(id)}/suppression`, { reason }),
    listing_removal_withdraw: ({ id }) => del(`/v1/catalogue/fiche/${enc(id)}/suppression`),
    duplicates_of: ({ id }) => (/^[0-9a-f]{32}$/i.test(id) ? get(`/v1/doublons/fiche/${id}`) : []),
    follow_add: ({ work, title }) => post('/v1/suivis', { work, title }),
    follow_set: ({ work, quality, auto }) => put(`/v1/suivis/${enc(work)}`, { quality, auto }),
    follow_remove: ({ work }) => del(`/v1/suivis/${enc(work)}`),
    follows_seen: () => post('/v1/suivis/vus'),
    follows_seasons: () => get('/v1/suivis/saisons'),
    follow_backdrop: ({ work }) => get(`/v1/suivis/fond/${enc(work)}`),
    goal_set: ({ id, target }) => (target == null ? del(`/v1/objectifs/${enc(id)}`) : put(`/v1/objectifs/${enc(id)}`, target)),
    wishes_search: ({ query }) => get(`/v1/demandes/recherche?q=${enc(String(query).slice(0, 100).trim())}`),
    wish_add: ({ kind, tmdb, pseudo }) => post('/v1/demandes', { kind, tmdb, pseudo }),
    wish_withdraw: ({ work }) => del(`/v1/demandes/${enc(work)}`),
    weather: ({ city, language }) => get(`/v1/meteo?ville=${enc(city)}&langue=${enc(language)}`),
    trailer_open: async ({ id, lang }) => {
        const { url } = await get(`/v1/catalogue/bande-annonce/${enc(id)}?langue=${enc(lang)}`);
        if (/^https:\/\//.test(url ?? '')) window.open(url, '_blank', 'noopener');
    },

    // Torrents.
    torrent_trackers: ({ id }) => get(torrentPath(id)),
    torrent_trackers_add: ({ id, urls }) => post(torrentPath(id), { urls }),
    torrent_trackers_remove: ({ id, url }) => post(torrentPath(id, '/retirer'), { url }),
    torrent_trackers_check: ({ id }) => post(torrentPath(id, '/verifier')),
    torrent_file: async ({ magnet }) => {
        const reply = await post('/v1/torrents/fichier', { magnet });
        if (reply.state !== 'pret') return reply;
        const name = `${String(reply.name || 'veldra').replace(/[\\/:*?"<>|]/g, '_').slice(0, 150)}.torrent`;
        return { state: 'enregistre', path: saveFile(name, reply.torrent, { type: 'application/x-bittorrent' }) };
    },
    subtitles_download: ({ fileId }) => post('/v1/sous-titres/telecharger', { file_id: fileId }),
    maker_status: () => get('/v1/outils/torrent'),
    maker_start: ({ path, trackers }) => post('/v1/outils/torrent', { path, trackers }),
    compat_status: ({ id, index, lang, start }) => http(start ? 'POST' : 'GET', `/v1/lisible/${enc(id)}/${Number(index)}?langue=${enc(lang)}`),
    ffmpeg_status: ({ install }) => http(install ? 'POST' : 'GET', '/v1/ffmpeg'),
    open_magnet: ({ magnet }) => { window.location.href = magnet; },

    // Seedbox and "where to download".
    seedbox_get: () => get('/v1/seedbox'),
    seedbox_save: ({ kind, url, username, password }) => put('/v1/seedbox', { kind, url, username, password: password ?? null }),
    seedbox_forget: () => del('/v1/seedbox'),
    seedbox_status: () => get('/v1/seedbox/etat'),
    seedbox_send: ({ magnet }) => post('/v1/seedbox/envoyer', { magnet }),
    seedbox_publish: ({ hash, pseudo, category }) => post('/v1/seedbox/publier', { hash, category: category ?? null, pseudo: pseudo ?? '' }),
    seedbox_unpublish: ({ hash }) => del(`/v1/seedbox/publier/${enc(hash)}`),
    destination_get: () => get('/v1/destination'),
    destination_save: ({ mode, client }) => put('/v1/destination', { mode: mode ?? null, client: client ?? null }),
    client_test: () => post('/v1/destination/tester'),
    client_send: ({ magnet }) => post('/v1/destination/envoyer', { magnet }),

    // API keys: kept by the server.
    api_keys: () => get('/v1/cles-api'),
    api_key_set: ({ id, value }) => put('/v1/cles-api', { id, value }),
    api_key_test: ({ id }) => post(`/v1/cles-api/${enc(id)}/tester`),

    // Shop.
    shop_list: ({ form, q }) => get(`/v1/boutique?forme=${enc(form ?? '')}&q=${enc(q ?? '')}`),
    shop_preview: ({ id }) => get(`/v1/boutique/${enc(id)}/apercu`),
    shop_install: ({ id }) => post(`/v1/boutique/${enc(id)}/installer`),
    shop_screenshots: ({ id }) => post(`/v1/boutique/${enc(id)}/captures`),
    shop_auto: ({ id, auto }) => post(`/v1/boutique/${enc(id)}/auto`, { auto }),
    shop_uninstall: ({ id }) => del(`/v1/boutique/${enc(id)}`),
    shop_hide: ({ id, hidden }) => post(`/v1/boutique/${enc(id)}/masquer`, { hidden }),
    shop_hide_author: ({ key, hidden }) => post(`/v1/boutique/auteur/${enc(key)}/masquer`, { hidden }),
    shop_publish: ({ payload }) => post('/v1/boutique/publier', payload),
    shop_installed: () => get('/v1/boutique/installes'),
    plugins_list: () => get('/v1/boutique/plugins'),
    plugin_test_load: ({ packageB64 }) => post('/v1/boutique/plugins/essai', { package_b64: packageB64 }),
    plugin_test_remove: () => del('/v1/boutique/plugins/essai'),

    torznab_get: () => get('/v1/torznab'),
    torznab_renew_key: () => post('/v1/torznab/cle'),
    torznab_set_lan: ({ lan }) => put('/v1/torznab', { lan }),

    // Forum: read with the account's key ("me": my posts, my votes); what
    // is written is signed by the server with the account (`/web/me/forum`),
    // as the chat is.
    forum_topics: async ({ category }) => get(`/v1/forum/topics?category=${enc(category ?? '')}&me=${await meOrNone()}`),
    forum_topic: async ({ id, sort }) => get(`/v1/forum/topic/${enc(id)}?sort=${enc(sort ?? '')}&me=${await meOrNone()}`),
    forum_useful_people: async ({ post: id }) => get(`/v1/forum/useful/${enc(id)}?me=${await meOrNone()}`),
    forum_moderation: async () => get(`/v1/forum/moderation?me=${await meOrNone()}`),
    forum_moderation_save: ({ prefs }) => post('/v1/forum/moderation', prefs),
    forum_lists: async () => get(`/v1/forum/lists?me=${await meOrNone()}`),
    forum_post: ({ post: draft }) => post('/web/me/forum/post', draft),
    forum_useful: ({ post: id, on }) => forumSignal('useful', id, '', on),
    forum_report: ({ post: id, reason, on }) => forumSignal('report', id, reason, on),
    forum_ok: ({ post: id, on }) => forumSignal('ok', id, '', on),
    forum_appeal: ({ post: id, text }) => forumSignal('appeal', id, text, true),
    forum_tool: ({ kind, target, reason, on }) => forumSignal(kind, target, reason, on),
    // As the app: the block itself, then its public signal (best effort).
    forum_block: async ({ user, pseudo, on }) => {
        if (!/^[0-9a-f]{64}$/i.test(user ?? '')) throw 'Personne inconnue.';
        if (on) await post('/v1/messagerie/masques', { user, pseudo });
        else await del(`/v1/messagerie/masques/${enc(user)}`);
        if (user !== myKey) await forumSignal('block', user, '', on).catch(() => null);
        return {};
    },
    forum_list_publish: ({ name, about, posts, authors }) => post('/web/me/forum/list', { name, about, posts, authors }),
    forum_follow: ({ author, on }) => post('/v1/forum/follow', { author, on }),
    forum_reports: async () => get(`/v1/forum/reports?me=${await me()}`),
    forum_review: async () => get(`/v1/forum/review?me=${await me()}`),
    forum_review_skip: ({ post: id }) => {
        if (!/^[0-9a-f]{32}$/i.test(id ?? '')) throw 'Message introuvable.';
        return post('/v1/forum/review/skip', { post: id });
    },
    forum_open_link: ({ url }) => {
        if (!isForumLink(url)) throw 'Adresse refusée : seules les adresses https:// s\'ouvrent.';
        window.open(url, '_blank', 'noopener,noreferrer');
    },
    forum_journal: () => get('/v1/forum/journal'),
    forum_voters: ({ post }) => get(`/v1/forum/voters/${enc(post)}`),

    // Files: the server's folders, files sent or saved by the browser.
    pick_folder: () => browseFolders(),
    pick_file: () => browseFolders({ mode: 'file' }),
    open_folder: ({ path }) => browseFolders({ mode: 'view', start: path }).then(() => null),

    // Casting to a TV: the server looks for the TVs of its own network.
    tv_list: () => get('/v1/tele'),
    tv_search: () => post('/v1/tele/chercher'),
    tv_send: ({ tv, torrent, index, compat }) => {
        if (!/^[0-9a-f]{40}$/i.test(torrent)) throw 'Téléchargement introuvable.';
        return post('/v1/tele/envoyer', { tv, torrent, index, compat: compat ?? null });
    },
    tv_control: ({ tv, action }) => {
        if (!['lecture', 'pause', 'stop'].includes(action)) throw 'Commande inconnue.';
        return post('/v1/tele/commande', { tv, action });
    },

    // API keys: the provider's page opens in a new tab; the key is pasted back here.
    key_helper_open: ({ provider }) => {
        const url = KEY_PAGES[provider];
        if (!url) throw 'Service inconnu.';
        window.open(url, '_blank', 'noopener,noreferrer');
        return { paste: true };
    },
    pick_torrent_file: async () => (await uploadTorrents(false))[0] ?? null,
    pick_torrent_files: () => uploadTorrents(true),
    save_text_file: ({ name, text }) => saveFile(name, text, { text: true }),

    // Full screen: the browser's own.
    fullscreen_enter: () => document.documentElement.requestFullscreen?.().catch(() => {}),
    fullscreen_leave: () => (document.fullscreenElement ? document.exitFullscreen() : null),
    fullscreen_mode: ({ on }) => (on ? document.documentElement.requestFullscreen?.().catch(() => {}) : document.fullscreenElement && document.exitFullscreen()),
    update_restart: () => { location.reload(); },
    firewall_state: () => ({ supported: false, kind: 'aucun' }),

    // Settings › This server: the server drives itself.
    server_get: () => ({ connections: [], active: null, web: true }),
    server_job: () => ({ job: null }),
    server_state: () => get('/web/server/etat'),
    server_config: ({ config }) => put('/web/server/config', config),
    server_log: () => get('/web/server/journal'),
    server_action: ({ action }) => post('/web/server/action', { action }),
    server_torznab: ({ action }) => post('/web/server/torznab', { action }),
    server_web_page: ({ active, access }) => put('/web/server/pageweb', { active, acces: access }),
    server_web_open: () => ({ url: location.origin }),
    server_alerts: async () => (await get('/web/server/alertes')).prefs ?? {},
    server_alerts_save: async ({ prefs }) => {
        const current = await get('/web/server/alertes');
        return put('/web/server/alertes', { ...current, prefs });
    },
    // Settings › About: the server's versions; links open in a new tab.
    about_info: () => ({
        web: true,
        version: server.version,
        server_version: server.server_version,
        build: server.build,
        commit: server.commit,
        os: server.os,
        arch: server.arch,
        kind: server.type,
    }),
    open_project_link: ({ url }) => {
        if (!PROJECT_LINKS.some((p) => url === p || url.startsWith(`${p}/`) || url.startsWith(`${p}?`))) throw 'Lien refusé.';
        window.open(url, '_blank', 'noopener');
    },
    this_server_alerts: () => get('/web/server/alertes'),
    this_server_alerts_save: ({ alerts }) => put('/web/server/alertes', alerts),
    this_server_alerts_test: () => post('/web/server/alertes/essai'),
    this_server_account: async () => {
        const reply = await post('/web/compte/etat');
        return { ...(reply.account ?? {}), mode: reply.mode, code_left: reply.code_left };
    },
    // The server key is the server's own: no copy on a PC to show here.
    server_key_info: () => ({ web: true }),
    this_server_code: () => post('/web/compte/code'),
};

export const webBackend = {
    async call(command, args = {}) {
        const run = commands[command];
        if (!run) throw UNAVAILABLE;
        return run(args);
    },
    /** Where the page serves the Shop plugin files, for this session (media.rs). */
    pluginBase() {
        return `${location.origin}/web/plugin/${server.plugins ?? 'none'}/`;
    },
    /** A downloaded file for the built-in viewer, served by the page (media.rs). */
    mediaUrl(id, index, compat = null) {
        if (!/^[0-9a-f]{40}$/i.test(id)) throw 'Téléchargement introuvable.';
        return `/web/media/${id.toLowerCase()}/${Number(index)}${compat ? `/compat/${compat}` : ''}`;
    },
};

/**
 * First start (setup.js): the server has no account yet. Creating or
 * restoring signs in at once; linking an app gives a code, then the app's
 * password signs in (`signIn`, without reloading the page).
 */
export const webSetup = {
    refresh,
    checkPseudo: (pseudo) => post('/web/setup/pseudo', { pseudo }),
    create: async (pseudo, password) => {
        const reply = await post('/web/setup/create', sealed({ password }, { pseudo }));
        await refresh();
        return reply;
    },
    restore: async (file, password, accountPassword) => {
        const { data } = await readFile(file);
        const reply = await post('/web/setup/restore', sealed({ password, account_password: accountPassword ?? '' }, { file: data }));
        await refresh();
        return reply;
    },
    code: () => post('/web/setup/code'),
    signIn: async (password) => {
        const { salt, iterations, challenge } = await get('/web/defi');
        const key = await pbkdf2(utf8(password), fromHex(salt), iterations);
        const proof = hex(hmac(key, utf8(challenge)));
        await post('/web/connexion', { pseudo: server.compte?.pseudo ?? '', challenge, proof, remember: false });
        return refresh();
    },
    settingsGet: () => get('/v1/settings'),
    settingsPut: (settings) => put('/v1/settings', settings),
    pickFolder: () => browseFolders(),
};

/** Server name and username, for the page banner. */
export function webServer() {
    return server;
}
