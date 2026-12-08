/**
 * Réglages › Serveur : toutes les connexions enregistrées (serveurs Linux
 * par SSH, conteneurs Docker et NAS en connexion directe), et le pilotage
 * du relais Veldra Mesh de celle à laquelle on est connecté.
 * « Enregistrer » range une connexion ; « Se connecter » (dans la liste)
 * choisit celle qu'on pilote. Le relais n'a aucune interface web : tout
 * passe par cette page, qui relit son état toute seule tant qu'elle est
 * affichée.
 */
import { api } from '../api.js';
import { t } from '../i18n.js';
import { el, errorMessage, icon, setLoading, toast } from '../ui.js';
import { connectionEditor } from './connexion.js';
import { connectionList } from './connexions.js';
import { relayConfigForm } from './config.js';
import { relayPanel } from './relais.js';
import { relayTorznab } from './torznab.js';

const PAGE = 's-serveur';
const REFRESH_MS = 30_000;
const TYPE_ICON = { linux: 'server', docker: 'package', nas: 'layers' };

export function initServeur() {
    const section = document.getElementById(PAGE);
    if (!section) return;
    /** Connexion pilotée (ou null). */
    let current = null;
    let timer = null;
    let visible = false;

    const editor = connectionEditor({
        onSaved: (list) => { connections.show(list); refresh(); },
    });
    const connections = connectionList({
        onAdd: () => editor.open(),
        onEdit: (c) => editor.open(c),
        onConnected: (c, test, error) => {
            current = c;
            showSystem(test, error);
            if (test) refresh();
        },
        onDisconnected: () => { current = null; showSystem(null); draw(null); },
        onChanged: () => refresh(),
    });

    const currentIcon = el('span', { class: 'srv-conn__icon' });
    const currentName = el('span', { class: 'srv-current__name' });
    const currentType = el('span', { class: 'srv-conn__type' });
    const systemInfo = el('dl', { class: 'kv' });
    const trust = el('button', { class: 'btn btn--ghost btn--sm', type: 'button', text: t('srv.trust'), hidden: true });
    const currentAddr = el('span', { class: 'srv-conn__addr' });
    const currentHead = el('div', { class: 'section__group srv-current', hidden: true },
        el('div', { class: 'srv-current__title' }, currentIcon,
            el('span', { class: 'srv-current__text' },
                el('span', { class: 'srv-current__label', text: t('srv.piloting') }),
                el('span', { class: 'srv-conn__title' }, currentName, currentType),
                currentAddr)),
        systemInfo, el('div', { class: 'row' }, trust));
    const relay = relayPanel({ onChanged: () => refresh() });
    const settings = relayConfigForm({ onApplied: () => setTimeout(refresh, 4000) });
    const torznab = relayTorznab();
    const journalText = el('pre', { class: 'srv-journal' });
    const journalButton = el('button', { class: 'btn btn--ghost btn--sm', type: 'button', text: t('srv.refresh') });
    const journal = el('details', { class: 'section__group srv-journal-box' },
        el('summary', { class: 'section__group-title', text: t('srv.journal') }),
        el('div', { class: 'row' }, journalButton), journalText);

    section.replaceChildren(
        el('div', { class: 'section__head' },
            el('h2', { class: 'section__title', text: t('srv.title') }),
            el('p', { class: 'section__text', text: t('srv.text') })),
        connections.root, editor.form, currentHead, relay.root, settings.form, journal, torznab.root);

    trust.addEventListener('click', async () => {
        setLoading(trust, true);
        try {
            showSystem(await api.serveurTrust());
            toast(t('srv.trusted'));
            refresh();
        } catch (err) {
            toast(errorMessage(err), 'error');
        } finally {
            setLoading(trust, false);
        }
    });
    journal.addEventListener('toggle', () => { if (journal.open) loadJournal(); });
    journalButton.addEventListener('click', loadJournal);

    async function loadJournal() {
        setLoading(journalButton, true);
        try {
            const { text } = await api.serveurJournal();
            journalText.textContent = text.trim() || t('srv.journalEmpty');
            journalText.scrollTop = journalText.scrollHeight;
        } catch (err) {
            journalText.textContent = errorMessage(err);
        } finally {
            setLoading(journalButton, false);
        }
    }

    function showSystem(test, error) {
        trust.hidden = !(error && /clé du serveur a changé|server key changed/i.test(error));
        if (!test) {
            systemInfo.replaceChildren();
            return;
        }
        systemInfo.replaceChildren(
            el('dt', { text: t('srv.system') }), el('dd', { text: [test.system, test.machine, test.user].filter(Boolean).join(' · ') }),
            ...(test.fingerprint ? [el('dt', { text: t('srv.fingerprint') }), el('dd', { class: 'break', text: test.fingerprint })] : []));
    }

    function draw(state, error) {
        const known = Boolean(current);
        currentHead.hidden = !known;
        if (known) {
            currentIcon.className = `srv-conn__icon srv-conn__icon--${current.type}`;
            currentIcon.replaceChildren(icon(TYPE_ICON[current.type] ?? 'server'));
            currentName.textContent = current.name;
            currentAddr.textContent = current.kind === 'ssh' ? `${current.username}@${current.host}:${current.port}` : `${current.host}:${current.port}`;
            currentType.textContent = t(`srv.type${current.type[0].toUpperCase()}${current.type.slice(1)}`);
        }
        relay.root.hidden = !known;
        settings.form.hidden = !state?.installed;
        journal.hidden = !state?.installed;
        if (known) relay.show(state ? { ...state, user: current.username } : null, error);
        if (state?.installed) settings.fill(state);
        torznab.show(known ? state : null, current);
    }

    async function refresh() {
        clearTimeout(timer);
        let list;
        try {
            list = await api.serveurConnections();
        } catch (err) {
            toast(errorMessage(err), 'error');
            return;
        }
        current = list.connections.find((c) => c.id === list.active) ?? null;
        connections.show(list);
        if (!current) {
            draw(null);
            return;
        }
        try {
            draw(await api.serveurState());
            connections.setLive('ok');
        } catch (err) {
            draw(null, errorMessage(err));
            connections.setLive('erreur');
            if (/clé du serveur a changé/i.test(errorMessage(err))) showSystem(null, errorMessage(err));
        }
        if (visible) timer = setTimeout(refresh, REFRESH_MS);
    }

    draw(null);
    document.addEventListener('settings:shown', (event) => {
        visible = event.detail === PAGE;
        if (visible) {
            refresh();
            relay.resumeJob();
        } else {
            clearTimeout(timer);
            relay.hide();
        }
    });
}
