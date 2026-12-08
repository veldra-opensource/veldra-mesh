/**
 * Réglages › Serveur : liste des connexions enregistrées (serveurs Linux,
 * Docker, NAS), chacune avec son nom, son type et son état. On se connecte
 * à l'une d'elles (une seule pilotée à la fois), on en ajoute, on en
 * modifie, on en supprime.
 */
import { api } from '../api.js';
import { t } from '../i18n.js';
import { el, errorMessage, formatDate, icon, setLoading, toast } from '../ui.js';

const TYPE_ICON = { linux: 'server', docker: 'package', nas: 'layers' };
const TYPE_LABEL = { linux: 'srv.typeLinux', docker: 'srv.typeDocker', nas: 'srv.typeNas' };

/** Adresse lisible : identifiant@hôte:port (SSH) ou hôte:port (direct). */
function address(c) {
    const where = `${c.host}:${c.port}`;
    return c.kind === 'ssh' && c.username ? `${c.username}@${where}` : where;
}

export function connectionList({ onAdd, onEdit, onConnected, onDisconnected, onChanged }) {
    const add = el('button', { class: 'btn btn--primary btn--sm', type: 'button' }, icon('plus', 'icon--sm'), el('span', { text: t('srv.add') }));
    const list = el('ul', { class: 'srv-conns' });
    const empty = el('div', { class: 'srv-conns__empty', hidden: true },
        icon('server', 'icon--lg'),
        el('p', { class: 'section__text', text: t('srv.empty') }));
    const root = el('div', { class: 'section__group' },
        el('div', { class: 'srv-conns__head' },
            el('h3', { class: 'section__group-title', text: t('srv.connections') }), add),
        empty, list);

    let data = { connections: [], active: null };
    /** État vivant de la connexion active : 'ok', 'erreur' ou null (pas encore lu). */
    let live = null;
    /** Connexion dont on demande la confirmation de suppression. */
    let confirming = null;

    add.addEventListener('click', () => onAdd());

    function badge(c) {
        if (c.id === data.active) {
            if (live === 'erreur') return el('span', { class: 'badge badge--warning', text: t('srv.stateUnreachable') });
            return el('span', { class: 'badge badge--success srv-conn__live' }, el('span', { class: 'srv-conn__dot' }), el('span', { text: t('srv.stateConnected') }));
        }
        if (c.last_ok) return el('span', { class: 'badge badge--muted', text: t('srv.stateLast', { date: formatDate(c.last_ok) }) });
        return el('span', { class: 'badge badge--muted', text: t('srv.stateNever') });
    }

    function row(c) {
        const active = c.id === data.active;
        const connect = el('button', { class: `btn btn--${active ? 'ghost' : 'primary'} btn--sm`, type: 'button' },
            icon(active ? 'close' : 'play', 'icon--sm'), el('span', { text: t(active ? 'srv.disconnect' : 'srv.connectTo') }));
        connect.addEventListener('click', () => (active ? disconnect(connect) : connectTo(c, connect)));
        const edit = el('button', { class: 'btn btn--ghost btn--sm btn--icon', type: 'button', title: t('srv.edit'), 'aria-label': t('srv.edit') }, icon('edit', 'icon--sm'));
        edit.addEventListener('click', () => onEdit(c));
        const remove = el('button', { class: 'btn btn--ghost btn--sm btn--icon', type: 'button', title: t('srv.delete'), 'aria-label': t('srv.delete') }, icon('trash', 'icon--sm'));
        remove.addEventListener('click', () => { confirming = c.id; draw(); });
        const item = el('li', { class: `srv-conn${active ? ' srv-conn--active' : ''}`, dataset: { id: c.id } },
            el('span', { class: `srv-conn__icon srv-conn__icon--${c.type}` }, icon(TYPE_ICON[c.type] ?? 'server')),
            el('span', { class: 'srv-conn__main' },
                el('span', { class: 'srv-conn__title' },
                    el('span', { class: 'srv-conn__name', text: c.name }),
                    el('span', { class: 'srv-conn__type', text: t(TYPE_LABEL[c.type] ?? 'srv.typeLinux') }),
                    badge(c)),
                el('span', { class: 'srv-conn__meta' },
                    el('span', { class: 'srv-conn__addr', text: address(c) }),
                    el('span', { text: t(c.kind === 'ssh' ? (c.auth === 'key' ? 'srv.viaKey' : 'srv.viaPassword') : 'srv.viaToken') }))),
            el('span', { class: 'srv-conn__actions' }, connect, edit, remove));
        if (confirming === c.id) {
            const yes = el('button', { class: 'btn btn--danger btn--sm', type: 'button', text: t('srv.deleteYes') });
            yes.addEventListener('click', () => removeConn(c, yes));
            item.append(el('div', { class: 'alert alert--info srv-conn__confirm' },
                el('p', { text: t('srv.deleteAsk', { name: c.name }) }),
                el('div', { class: 'row' }, yes,
                    el('button', { class: 'btn btn--ghost btn--sm', type: 'button', text: t('srv.cancel'), onclick: () => { confirming = null; draw(); } }))));
        }
        return item;
    }

    function draw() {
        empty.hidden = data.connections.length > 0;
        list.replaceChildren(...data.connections.map(row));
    }

    async function connectTo(c, button) {
        setLoading(button, true);
        try {
            const test = await api.serveurConnect(c.id);
            data = { ...data, active: c.id };
            live = 'ok';
            toast(t('srv.connected', { host: c.name }));
            onConnected(c, test);
        } catch (err) {
            toast(errorMessage(err), 'error');
            onConnected(c, null, errorMessage(err));
        } finally {
            setLoading(button, false);
            onChanged();
        }
    }

    async function disconnect(button) {
        setLoading(button, true);
        try {
            await api.serveurDisconnect();
            toast(t('srv.disconnected'));
            onDisconnected();
        } catch (err) {
            toast(errorMessage(err), 'error');
        } finally {
            setLoading(button, false);
            onChanged();
        }
    }

    async function removeConn(c, button) {
        setLoading(button, true);
        try {
            const wasActive = c.id === data.active;
            show(await api.serveurDelete(c.id));
            toast(t('srv.deleted', { name: c.name }));
            if (wasActive) onDisconnected();
        } catch (err) {
            toast(errorMessage(err), 'error');
        } finally {
            confirming = null;
            draw();
        }
    }

    /** `state` : { connections, active } du service ; `liveState` : 'ok', 'erreur' ou null. */
    function show(state, liveState = live) {
        data = { connections: state.connections ?? [], active: state.active ?? null };
        live = data.active ? liveState : null;
        draw();
    }

    return { root, show, setLive: (s) => { live = s; draw(); }, active: () => data.connections.find((c) => c.id === data.active) ?? null };
}
