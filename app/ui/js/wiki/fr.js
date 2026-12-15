/**
 * Articles du wiki, en français. Format des blocs : voir js/wiki.js.
 * Pour ajouter un guide : un nouvel objet dans la liste (et sa version
 * anglaise dans en.js, avec le même `id`).
 */
export const articles = [
    {
        id: 'torznab',
        icon: 'search',
        title: "Brancher Prowlarr, Sonarr et Radarr (Torznab)",
        summary: "Faire chercher Prowlarr dans votre catalogue Veldra Mesh, comme dans un indexeur.",
        blocks: [
            { p: "**Prowlarr** gère les « indexeurs » (les sites où chercher des torrents) pour **Sonarr** (séries) et **Radarr** (films). Veldra Mesh peut se présenter à lui comme un indexeur au format **Torznab** : Prowlarr cherche alors dans votre catalogue Veldra Mesh." },
            { p: "Tout reste chez vous : Prowlarr interroge le catalogue de **votre PC**, rien ne part sur Internet. La clé ne donne accès qu'à la recherche, jamais au reste de Veldra Mesh." },
            { go: "Ouvrir Réglages › Torznab", view: 'reglages', page: 's-torznab' },

            { h: "Ce qu'il vous faut" },
            { list: [
                "Veldra Mesh allumé sur ce PC.",
                "Prowlarr installé (sur ce PC, ou sur un NAS ou un autre appareil de la maison).",
                "Dans **Réglages › Torznab**, trois informations : l'**adresse** (comme `http://192.168.1.20:47811/torznab`, l'adresse locale de votre PC), le **chemin de l'API** (`/api`) et la **clé d'API**. Les boutons **Copier** les mettent dans le presse-papiers.",
            ] },

            { h: "Cas 1 : Prowlarr est installé sur ce PC" },
            { steps: [
                "Ouvrez Prowlarr dans votre navigateur (souvent `http://localhost:9696`).",
                "Allez dans **Indexers**, puis cliquez sur **Add Indexer**.",
                "Dans la recherche, tapez `Torznab` et choisissez **Generic Torznab**.",
                "**Name** : écrivez `Veldra Mesh`.",
                "**URL** : collez l'adresse copiée dans Réglages › Torznab, comme `http://192.168.1.20:47811/torznab` (`http://127.0.0.1:47811/torznab` marche aussi quand Prowlarr est installé directement sur ce PC, hors Docker).",
                "**API Path** : laissez ou écrivez `/api`.",
                "**API Key** : collez la clé copiée dans Réglages › Torznab.",
                "Cliquez sur **Test** : une coche verte doit apparaître. Puis cliquez sur **Save**.",
            ] },

            { h: "Cas 2 : Prowlarr est sur un NAS, un autre PC ou dans Docker" },
            { p: "L'adresse `127.0.0.1` désigne toujours la machine (ou le conteneur) de Prowlarr lui-même : ailleurs que sur ce PC, il faut l'adresse locale du PC, comme `192.168.1.20`." },
            { steps: [
                "Dans **Réglages › Torznab**, vérifiez que **Ouvrir au réseau local** est activé (c'est le réglage par défaut).",
                "L'**Adresse (URL)** affichée est alors celle du PC sur votre réseau, comme `http://192.168.1.20:47811/torznab`. Mettez-la dans le champ **URL** de Prowlarr (le chemin reste `/api`, la clé ne change pas).",
                "Si Windows (ou le pare-feu du PC) demande d'autoriser Veldra Mesh, acceptez pour le **réseau privé** : le port utilisé est 47811. Sous Linux, **Réglages › Réseau › Autoriser dans le pare-feu** l'ouvre au réseau local seulement.",
            ] },
            { tip: "Prowlarr dans Docker sur ce même PC ? Pour lui, `127.0.0.1` désigne le conteneur, pas votre PC : utilisez aussi l'adresse locale du PC (`192.168.…`) affichée dans les Réglages." },
            { warn: "N'ouvrez jamais le port 47811 dans votre box. Veldra Mesh refuse de toute façon les adresses d'Internet : seules celles du réseau local (box, Docker, Tailscale) peuvent faire une recherche, avec la clé. Le reste de Veldra Mesh ne répond qu'à ce PC." },

            { h: "Faire profiter Sonarr et Radarr" },
            { p: "Inutile d'ajouter Veldra Mesh dans Sonarr et Radarr à la main : Prowlarr leur transmet ses indexeurs." },
            { steps: [
                "Dans Sonarr (ou Radarr), ouvrez **Settings › General** et copiez l'**API Key**.",
                "Dans Prowlarr, ouvrez **Settings › Apps**, cliquez sur **+**, puis sur **Sonarr** (ou **Radarr**).",
                "**Prowlarr Server** : `http://localhost:9696` ; **Sonarr Server** : `http://localhost:8989` (Radarr : `http://localhost:7878`) ; collez l'API Key ; **Sync Level** : **Full Sync**.",
                "Cliquez sur **Test** puis **Save**. Quelques secondes plus tard, Veldra Mesh apparaît dans les indexeurs de Sonarr ou Radarr.",
            ] },
            { p: "Sonarr et Radarr envoient ensuite ce qu'ils choisissent à **leur** logiciel de téléchargement (qBittorrent, Transmission…), comme avec n'importe quel indexeur." },

            { h: "Ce que Prowlarr trouve" },
            { list: [
                "Les fiches du catalogue de ce PC, avec leur nom de torrent, leur taille, leur date, leur catégorie et leur lien magnet.",
                "Les mêmes règles que dans le catalogue : partageurs masqués, contenu X (s'il est masqué) et torrents morts n'apparaissent pas.",
                "Quand votre catalogue trouve peu de résultats (moins de 5), la question est aussi posée aux autres Veldra Mesh, si l'échange avec les pairs est activé.",
                "Les recherches par identifiant TMDB marchent. Une recherche uniquement par identifiant IMDb ou TVDB ne renvoie rien (les fiches ne connaissent que TMDB).",
            ] },

            { h: "Ça ne marche pas ?" },
            { list: [
                "**Le Test échoue** : vérifiez que Veldra Mesh est allumé, et que l'URL et la clé ont été collées sans espace en trop.",
                "**Unauthorized / clé refusée** : la clé a peut-être été changée (bouton **Changer la clé**). Recopiez la nouvelle dans Prowlarr.",
                "**Prowlarr sur le NAS n'arrive pas à se connecter** : **Ouvrir au réseau local** est-il activé ? Le pare-feu du PC autorise-t-il le port 47811 ? L'URL est-elle bien l'adresse locale du PC (pas `127.0.0.1` ni `localhost`) ?",
                "**Peu de résultats** : le catalogue de votre PC ne contient que les fiches déjà reçues du réseau. Laissez Veldra Mesh allumé, il en reçoit de nouvelles en continu.",
            ] },
        ],
    },
    {
        id: 'serveur',
        icon: 'server',
        title: "Installer un relais avec Docker (serveur, NAS ou PC Linux)",
        summary: "Garder vos partages et les fiches du réseau en ligne 24 h/24, même PC éteint : un conteneur Docker suffit.",
        blocks: [
            { p: "Un **relais** est Veldra Mesh sans fenêtre, installé sur une machine qui reste allumée : un serveur loué (VPS), un vieux PC sous Linux ou un NAS. Il garde les fiches du réseau et les ressert aux nouveaux venus quand les PC sont éteints. Il peut aussi partager vos dossiers en permanence." },
            { p: "Le plus simple est de le lancer avec **Docker** : une image toute prête, `ghcr.io/veldra-opensource/veldra-mesh` (amd64 et arm64), un fichier `docker-compose.yml` et une commande. Le relais n'a **aucune page web** : il se pilote uniquement depuis l'application, dans **Réglages › Serveur**." },
            { go: "Ouvrir Réglages › Serveur", view: 'reglages', page: 's-serveur' },
            { table: [
                ["Votre machine", "Onglet à choisir dans Réglages › Serveur"],
                ["Toute machine avec Docker (serveur, PC Linux, Raspberry Pi 64 bits…)", "**Docker**"],
                ["NAS Synology ou QNAP", "**NAS**"],
                ["Serveur Debian ou Ubuntu sans Docker, joint par SSH", "**Linux (Debian, Ubuntu…)**"],
            ] },

            { h: "Avec Docker (conseillé)" },
            { p: "Dans **Réglages › Serveur**, onglet **Docker**, indiquez `PUID` et `PGID` (les numéros de votre compte, commande `id`) et, si vous voulez, les dossiers à partager : le fichier `docker-compose.yml` se remplit tout seul, prêt à copier. Sinon, le modèle du projet :" },
            { code: "curl -LO https://raw.githubusercontent.com/Veldra-opensource/veldra-mesh/main/docker-compose.yml\ndocker compose up -d\ndocker compose exec veldra-mesh veldrad jeton", copy: true },
            { steps: [
                "Sur la machine, dans un dossier vide, enregistrez le fichier sous le nom `docker-compose.yml` (pour le modèle, mettez vos `PUID` et `PGID`, et ajoutez sous `volumes:` les dossiers à partager, par exemple `- /srv/films:/partages/Films:ro`).",
                "Lancez `docker compose up -d`.",
                "`docker compose exec veldra-mesh veldrad jeton` affiche le **jeton du conteneur** (il apparaît aussi dans son journal au premier lancement). Copiez-le.",
                "Dans **Réglages › Serveur**, onglet **Docker**, indiquez l'**adresse locale de la machine** (comme `192.168.1.30`, sans `http://`), le port `47820`, et collez le jeton.",
                "Cliquez sur **Enregistrer et se connecter**. L'état du conteneur s'affiche.",
                "Sous **Dossiers partagés du NAS**, cochez les dossiers à partager, puis cliquez sur **Appliquer au relais**.",
            ] },
            { warn: "N'ouvrez jamais le port 47820 dans votre box : il sert seulement à l'application, sur le réseau local. Dans la box ou le pare-feu, ouvrez 47812 (TCP et UDP), 47813 (TCP) et 47814 (UDP)." },
            { tip: "Sur un serveur loué, l'application ne peut pas joindre le port 47820 par Internet : reliez-la par Tailscale (adresse `100.x.y.z`), ou choisissez plutôt l'onglet **Linux**, qui passe par SSH." },
            { p: "Sans docker compose, l'onglet **Docker** donne aussi la commande `docker run` équivalente. Le conteneur se met à jour en changeant d'image : `docker compose pull` puis `docker compose up -d`." },

            { h: "Sur un NAS Synology ou QNAP" },
            { p: "Onglet **NAS** de **Réglages › Serveur** : choisissez **Synology** ou **QNAP**, les étapes et le fichier `docker-compose.yml` s'adaptent à votre NAS (chemins `/volume1/…` ou `/share/…`)." },
            { list: [
                "**Synology** (DSM 7.2 ou plus récent) : installez **Container Manager**, créez le dossier `docker/veldra-mesh` (avec `donnees` et `telechargements`), puis **Projet › Créer** et collez le fichier. Le jeton est dans **Conteneur › veldra-mesh › Journal**.",
                "**QNAP** : installez **Container Station** (version 3 ou plus récente), créez `Container/veldra-mesh/donnees` et `telechargements`, puis **Applications › Créer** et collez le fichier. Le jeton est dans **Conteneurs › veldra-mesh › Journaux**.",
                "Ensuite, comme pour Docker : adresse locale du NAS, port `47820`, jeton, **Enregistrer et se connecter**.",
            ] },
            { p: "Mise à jour : le bouton de mise à jour de Container Manager (Projet › Action › Construire) ou de Container Station (Recréer)." },

            { h: "Sans Docker, sur un serveur Debian ou Ubuntu (SSH)" },
            { p: "Il vous faut l'adresse du serveur et un compte SSH (identifiant et mot de passe, ou clé SSH). Le serveur doit utiliser systemd, ce qui est le cas de Debian et Ubuntu." },
            { steps: [
                "Dans **Réglages › Serveur**, choisissez l'onglet **Linux (Debian, Ubuntu…)**.",
                "Remplissez **Adresse IP ou nom du serveur**, **Port SSH** (souvent `22`) et **Identifiant**.",
                "**Méthode** : **Mot de passe**, ou **Clé SSH** (bouton **Choisir le fichier de la clé…**, et sa phrase de passe si elle en a une).",
                "Cliquez sur **Enregistrer et se connecter**. À la première connexion, Veldra Mesh retient la clé du serveur : si elle change un jour, il refusera de se connecter tant que vous ne l'aurez pas acceptée.",
                "Cliquez sur **Installer le relais** et attendez la fin de l'envoi. Le message **Relais installé et démarré** confirme.",
                "Ouvrez les ports affichés sous **Ports** (ligne « À ouvrir sur le serveur ») dans le pare-feu de votre hébergeur, ou dans la box si le serveur est chez vous.",
                "Cliquez sur **Actualiser** : l'état doit indiquer **En marche** et **Joignable d'Internet : Oui**.",
            ] },
            { tip: "Avec un compte normal, tout reste dans ce compte (le relais continue de tourner après la déconnexion). Avec root, Veldra Mesh crée un compte système « veldra-relais » et ouvre lui-même les ports dans ufw s'il est actif." },
            { p: "Le mot de passe et la clé SSH sont rangés dans le trousseau de votre système, jamais dans un fichier." },

            { h: "Régler et surveiller le relais" },
            { list: [
                "**Réglages du relais** : place gardée pour les fiches, débit d'envoi maximal, contenu X relayé ou non, sources (œuvres libres d'Archive.org, fiches des autres Veldra Mesh). Cliquez sur **Appliquer au relais**.",
                "**Mises à jour** : un relais SSH reçoit tout seul les mises à jour signées du réseau. Le bouton **Mettre à jour maintenant** apparaît quand ce PC a une version plus récente.",
                "**Journal du relais** : en bas de la page, pour comprendre un problème.",
                "**Désinstaller** : au choix, en gardant les fiches ou en supprimant tout. **Oublier ce serveur** retire seulement la connexion de l'application, le relais continue de tourner.",
            ] },
            { p: "Votre relais apparaît anonymement (sans adresse ni pseudo) dans le **Maillage**, sous forme de losange vert. Il peut mettre jusqu'à 25 minutes à s'y montrer." },
        ],
    },
    {
        id: 'partages',
        icon: 'folder',
        title: "Partager un dossier (Mes partages)",
        summary: "Ajouter un partage, en un ou plusieurs torrents, avec NFO et description.",
        blocks: [
            { p: "Partager, c'est choisir un dossier de votre PC. Veldra Mesh en fait un **torrent**, le partage avec son moteur intégré et publie sa **fiche** dans le catalogue des autres utilisateurs. Vos fichiers ne sont ni copiés ni modifiés : ils restent où ils sont." },
            { go: "Ouvrir Mes partages", view: 'partages' },

            { h: "Ajouter un partage" },
            { steps: [
                "Dans la barre de gauche, ouvrez **Mes partages**, puis cliquez sur **Ajouter un partage**.",
                "**Dossier** : cliquez sur **Choisir…** et sélectionnez le dossier à partager.",
                "**Titre affiché** : le nom que les autres verront. Laissé vide, c'est le nom du dossier.",
                "**Catégorie** : film, série, musique, livre, logiciel, jeu… Elle sert à ranger la fiche dans le catalogue.",
                "**Description** (facultatif) : quelques lignes pour présenter le contenu.",
                "Cliquez sur **Enregistrer**. Le partage apparaît avec l'état **Préparation du torrent…** et un pourcentage : Veldra Mesh lit les fichiers une fois. Quand il affiche **Partagé**, c'est en ligne.",
            ] },
            { tip: "Un nom de dossier clair, comme `Le Titre (2021)`, aide Veldra Mesh à reconnaître l'œuvre et à trouver toute seule son affiche et son résumé." },
            { warn: "Laissez Veldra Mesh allumé : un partage n'est disponible que quand votre PC est en marche. Pour partager 24 h/24, voyez le guide « Installer un relais avec Docker (serveur, NAS ou PC Linux) »." },

            { h: "Un dossier rempli de films ou de séries : un torrent par sous-dossier" },
            { p: "Si votre dossier contient beaucoup d'œuvres (par exemple `Films/` avec un sous-dossier par film), cochez **Un torrent par sous-dossier (bibliothèque)**. Chaque sous-dossier devient alors son propre torrent, avec sa fiche et son affiche, au lieu d'un énorme torrent unique." },
            { list: [
                "Veldra Mesh coche cette case tout seul quand il trouve plusieurs sous-dossiers. Décochez-la pour partager le tout en un seul torrent.",
                "Les sous-dossiers ajoutés plus tard sont partagés automatiquement.",
                "Le partage affiche alors **Bibliothèque** et un compteur, par exemple « 12 partagés sur 14 ».",
            ] },

            { h: "Vous avez déjà le .torrent de ce dossier" },
            { p: "Le champ **Fichier .torrent existant (facultatif)** sert quand le dossier vient d'un torrent **public** que vous avez gardé. Veldra Mesh vérifie alors seulement les fichiers au lieu de tout relire, et partage le même torrent (sans son tracker). Le .torrent d'origine n'est pas modifié." },
            { warn: "Un .torrent **privé** (venant d'un tracker privé) est refusé : les règles de ces sites interdisent de le partager ailleurs. Laissez alors le champ vide, Veldra Mesh créera un torrent public." },

            { h: "Ajouter un NFO" },
            { p: "Un **NFO** est un petit fichier texte (extension `.nfo`) qui décrit une sortie : qualité, langues, notes de l'auteur… Veldra Mesh le joint à la fiche pour que les autres le lisent avant de télécharger." },
            { steps: [
                "Placez le fichier `.nfo` **dans le dossier partagé** (ou dans un de ses sous-dossiers). Pour un fichier partagé seul, mettez-le à côté avec le même nom, par exemple `film.mkv` et `film.nfo`.",
                "Ajoutez le partage comme d'habitude : le NFO est trouvé tout seul. S'il y en a plusieurs, le plus gros est pris.",
            ] },
            { tip: "Les vieux NFO aux dessins en caractères spéciaux (encodage DOS) sont bien convertis. Un NFO de plus de 64 Ko est ignoré, et seuls les 6 000 premiers caractères sont publiés." },

            { h: "Le bouton Infos" },
            { p: "Sur chaque partage, le bouton **Infos du partage (détails, NFO)** montre tout ce que sa fiche publie : résolution, codec, audio, langues, sous-titres, durée, le résumé de l'œuvre et le NFO. C'est exactement ce que verront les autres utilisateurs." },

            { h: "Modifier ou retirer un partage" },
            { list: [
                "**Modifier le partage** : changez le titre, la catégorie ou la description ; la fiche est republiée.",
                "**Supprimer** : Veldra Mesh arrête de partager, retire le partage de la liste et sa fiche du catalogue. **Vos fichiers restent sur le disque**, rien n'est effacé.",
            ] },
            { p: "En ajoutant un partage, vous en êtes responsable : ne partagez que ce que vous avez le droit de diffuser." },
        ],
    },
    {
        id: 'securite',
        icon: 'shield',
        title: "Comment Veldra Mesh vous protège",
        summary: "Compte, fiches signées, anti-spam, chiffrement, mises à jour : toutes les protections, en clair.",
        blocks: [
            { p: "Veldra Mesh n'a **aucun serveur central** : personne ne peut fermer le réseau, mais personne ne le surveille non plus. Chaque PC se protège donc lui-même, avec des règles écrites dans le code (open source, donc vérifiables par tous). Ce guide les passe toutes en revue." },
            { go: "Ouvrir Réglages › Confidentialité", view: 'reglages', page: 's-confidentialite' },

            { h: "Votre compte" },
            { list: [
                "Votre identité est une **clé Ed25519** créée sur votre PC. Le pseudo n'est qu'une étiquette, toujours montré avec une courte empreinte (comme `alice·40DF`) que personne ne peut copier.",
                "La clé privée est **chiffrée par votre mot de passe** (Argon2id puis XChaCha20-Poly1305) et ne quitte jamais votre PC. Un mot de passe oublié ne se récupère pas : pensez à la **sauvegarde chiffrée** du compte (Réglages › Compte).",
                "Les pseudos **sosies** (`Alice`, `Al1ce`, `аlice` en cyrillique…) sont refusés parmi les comptes de ce PC ; l'empreinte, elle, distingue toujours deux personnes.",
                "« Se souvenir de moi » range la clé dans le **trousseau sécurisé** du système, jamais dans un fichier. Les clés d'API (TMDB…) aussi.",
                "Aucun historique : ni recherches, ni fiches consultées. Aucune statistique d'usage n'est envoyée.",
            ] },

            { h: "Des fiches signées, impossibles à falsifier" },
            { list: [
                "Chaque fiche du catalogue est **signée** par la clé de son partageur. Une fiche modifiée en route, ou signée par quelqu'un d'autre, est **refusée**.",
                "Une fiche datée de plus de 24 h dans le futur est refusée (elle ne peut pas rester en tête du catalogue).",
                "Les avis, les propositions de sources, les messages du chat et les lettres au créateur sont signés de la même façon.",
            ] },

            { h: "Contre le spam" },
            { list: [
                "**Quota par partageur** : 2 000 fiches au plus (500 par jour) pour une clé neuve. Pour publier plus, le PC doit payer un **tampon de preuve de travail** (un calcul long, fait une seule fois) : une armée de faux comptes coûte cher.",
                "**Messages privés** : chacun porte une petite preuve de travail, et des quotas par expéditeur et par destinataire limitent le courrier en masse. Même chose pour les messages des fiches.",
                "**Recherches chez les autres** : 10 par minute par demandeur, 120 en tout ; au-delà, la réponse est refusée.",
                "La place réservée aux fiches des autres est plafonnée : les moins ouvertes sont oubliées en premier, jamais vos sources ni vos partages.",
                "Une source proposée par un autre utilisateur n'est **jamais ajoutée seule** : il faut cliquer. Seules les adresses https d'un site public, sans clé personnelle, peuvent être proposées.",
            ] },

            { h: "Ce qui est chiffré (et ce qui ne l'est pas)" },
            { table: [
                ["Échange", "Chiffré ?", "Détail"],
                ["Messages privés", "**Oui, de bout en bout**", "Seul le destinataire peut les lire, pas les PC qui les transportent. Les pièces jointes sont chiffrées avec, et les photos perdent leurs métadonnées (lieu…)."],
                ["Chat et salons des fiches", "Oui, entre les PC", "Signés et scellés pendant le voyage, mais un salon est **public** : tout utilisateur connecté peut le lire."],
                ["Échange des fiches entre Veldra", "Oui (Iroh, QUIC)", "Les anciennes versions passent encore en HTTP simple : les fiches y restent signées, donc infalsifiables."],
                ["Pilotage d'un relais (serveur, NAS)", "Oui (SSH)", "Voir le guide « Installer un relais avec Docker »."],
                ["Affiches et résumés (TMDB…)", "Oui (HTTPS)", ""],
                ["Téléchargement des torrents", "**Non**", "Comme dans tout client torrent, votre adresse IP est visible des pairs. Pour la cacher : **Réglages › VPN**."],
                ["DHT (annuaire BitTorrent)", "Non", "Standard BitTorrent, public par nature."],
            ] },
            { go: "Ouvrir Réglages › VPN", view: 'reglages', page: 's-vpn' },

            { h: "Votre PC reste fermé" },
            { list: [
                "L'application parle au service de Veldra Mesh seulement **sur ce PC** (`127.0.0.1`), avec une clé secrète.",
                "Torznab (Prowlarr) n'accepte que le **réseau local**, avec sa propre clé qui ne donne accès qu'à la recherche.",
                "L'ouverture automatique de la box (UPnP) est **coupée par défaut**.",
                "Les **torrents privés** (ceux d'un tracker privé, avec votre clé personnelle) ne sont **jamais** partagés ni publiés au catalogue : Veldra Mesh les refuse, pour ne pas faire fuiter votre clé ni vous faire bannir.",
            ] },

            { h: "Des mises à jour vérifiées" },
            { list: [
                "Chaque version est construite sur GitHub, jamais sur un PC, de façon **reproductible** : n'importe qui peut la refaire et obtenir les mêmes octets.",
                "Sa liste de fichiers est **signée** (Ed25519) après l'accord manuel du créateur. Votre PC vérifie la signature, le numéro (aucun retour en arrière) et l'empreinte SHA-256 de chaque fichier avant d'installer.",
                "Si GitHub ne répond plus, les autres Veldra prennent le relais, avec exactement les mêmes vérifications.",
                "Une nouvelle version **attend votre clic** sur **Installer**, sauf si vous avez choisi l'installation automatique.",
            ] },
            { go: "Ouvrir Réglages › Mises à jour", view: 'reglages', page: 's-maj' },

            { h: "Le code est contrôlé en continu" },
            { p: "Chaque modification passe par des contrôles automatiques avant de pouvoir sortir : failles connues des dépendances, analyse du code (CodeQL), image Docker du serveur, et **fuzzing** (des millions d'entrées piégées envoyées aux fonctions qui lisent le réseau). Puis toute la chaîne de tests sur une machine Windows et Linux, interface comprise." },
            { tip: "Vous pensez avoir trouvé une faille ? Ne la décrivez pas dans un message public : utilisez **Report a vulnerability** sur la page GitHub de Veldra Mesh (signalement privé)." },
        ],
    },
    {
        id: 'pieges',
        icon: 'alert',
        title: "Éviter les faux fichiers et les virus",
        summary: "Alerte sur les programmes cachés, partageurs masqués, torrents morts : ce que Veldra Mesh fait pour vous.",
        blocks: [
            { p: "Sur un réseau ouvert, n'importe qui peut publier. Veldra Mesh **n'ouvre jamais** un fichier téléchargé, mais il repère les pièges les plus courants et vous laisse écarter ceux qui les publient." },

            { h: "Alerte : un programme dans un film" },
            { p: "Un film ou une série qui contient un `.exe`, un `.scr`, un raccourci `.lnk` ou un script est presque toujours un piège. Dès que la liste des fichiers d'un torrent est connue, Veldra Mesh la regarde :" },
            { list: [
                "Hors des catégories **Logiciel** et **Jeu**, un programme déclenche une **alerte**, dans Téléchargements et sur la fiche. Les formes déguisées sont reconnues aussi (`film.mp4.exe`, noms Windows piégés).",
                "Le téléchargement est **mis en pause une fois**, comme si vous aviez cliqué sur Pause. Si vous le relancez, Veldra Mesh n'y touche plus. Réglage : **Réglages › Téléchargements**.",
                "Avant même de télécharger, le bouton **Vérifier les fichiers** d'une fiche donne la liste et la même analyse (rien n'est téléchargé, seule la liste est demandée aux pairs).",
            ] },
            { warn: "Un jeu ou un logiciel contient forcément des programmes : l'alerte ne s'applique pas à eux. Ne lancez un programme que s'il vient d'un partageur en qui vous avez confiance." },

            { h: "Écarter un partageur" },
            { list: [
                "Sur une fiche : **Masquer tout de…**. Tout ce que cette clé a publié disparaît de votre catalogue, n'est plus transmis aux autres et n'est plus accepté. Le masque vise la **clé**, pas le pseudo (que n'importe qui peut reprendre). Il reste sur votre PC.",
                "Dans le chat et les messages privés : **Bloquer** une personne cache ses messages.",
                "La liste des partageurs masqués est dans **Réglages › Catalogue**, où vous pouvez les rétablir.",
            ] },
            { go: "Ouvrir Réglages › Catalogue", view: 'reglages', page: 's-catalogue' },

            { h: "Les avis des autres" },
            { p: "Chaque fiche peut recevoir une note et un avis signés. Les partageurs dont les fiches sont mal notées sont rangés en bas du catalogue, ou cachés si vous le demandez. Tout est expliqué dans le guide « Avis et confiance des partageurs »." },

            { h: "Proposer la suppression d'une fiche" },
            { p: "Une fiche fausse, piégée, du spam ou un contenu choquant ? Tout en bas de la fiche, **Proposer la suppression**, puis choisissez la raison. Votre vote est signé et part vers les autres Veldra, comme un avis." },
            { list: [
                "Une seule voix ne change rien : il faut **au moins 3 personnes**. Le partageur de la fiche ne compte pas, et les comptes tout neufs comptent peu (contre les faux comptes).",
                "Une fois masquée, la fiche n'apparaît plus dans le catalogue, l'accueil, les alertes ni Torznab, pour personne.",
                "Elle n'est pas effacée : en tapant son **nom exact de torrent** ou son **empreinte** (ou un lien magnet), on la retrouve, avec la mention « Masquée par la communauté ».",
                "Vous pouvez retirer votre proposition à tout moment, depuis le même bouton.",
            ] },

            { h: "Torrents sans source masqués" },
            { p: "Toutes les 10 minutes, votre PC vérifie sur le réseau que des torrents du catalogue ont bien des sources. Une fiche dont les vérifications ne trouvent **aucune source** est retirée du catalogue, même si un autre utilisateur l'avait vue en ligne peu avant : un faux « vivant » ne suffit plus à la réafficher, il déclenche juste une nouvelle vérification. Elle revient dès qu'une source réapparaît. Les fiches d'Archive.org et les vôtres ne sont jamais masquées." },

            { h: "En préparation : 6 protections contre les virus" },
            { warn: "Pas encore dans l'application. Ces protections sont en cours de conception et arriveront dans une prochaine mise à jour." },
            { list: [
                "**Empreinte connue** : comparer l'empreinte de chaque fichier aux bases de virus connus (seule l'empreinte part, jamais le fichier).",
                "**Analyse à la fin du téléchargement** par l'antivirus du PC (Windows Defender, ClamAV sous Linux).",
                "**Signature de l'éditeur** des programmes Windows (Authenticode).",
                "**Indices de piège** : archive à mot de passe, programme minuscule dans un torrent énorme, double extension, raccourci, installeur dans un film.",
                "**Signaler un virus** : un bouton qui fait vite tomber la fiche quand plusieurs personnes le confirment.",
                "**Ancienneté** : un fichier partagé depuis longtemps par beaucoup de monde sans signalement est plus sûr qu'un fichier tout neuf.",
            ] },
        ],
    },
    {
        id: 'confiance',
        icon: 'users',
        title: "Avis et confiance des partageurs",
        summary: "Comment la note d'un partageur est calculée sur votre PC, à partir des avis laissés sur ses fiches.",
        blocks: [
            { p: "On ne note jamais une personne directement : on note ses **fiches**. Votre PC rassemble les avis signés laissés sur les fiches de chaque partageur et en tire son niveau de confiance. Le calcul est fait **chez vous**, sans serveur, et refait après chaque échange avec les autres Veldra." },

            { h: "Qui compte, et combien" },
            { list: [
                "**Vos propres avis** comptent le plus.",
                "Puis ceux des partageurs **en qui vous avez confiance** (ceux dont vous avez bien noté une fiche).",
                "Puis les comptes qui ont payé un **tampon de preuve de travail**, puis ceux qui donnent des avis depuis plus de deux semaines.",
                "Un compte **tout neuf** pèse peu. Un partageur sans avis part de zéro.",
            ] },

            { h: "Contre les faux comptes" },
            { list: [
                "Chaque auteur n'a **qu'une voix** par partageur (la moyenne de ses notes sur ses fiches).",
                "Le poids total de chaque sorte d'auteur est **plafonné** : tous les comptes neufs réunis ne pèsent pas plus qu'un seul auteur de confiance.",
                "Republier le torrent de quelqu'un d'autre ne vole ni ses avis ni sa confiance : un avis sur un torrent publié par plusieurs personnes ne compte pour personne.",
                "Les partageurs que vous avez masqués ne comptent pas : leurs fiches et leurs avis ont déjà quitté votre PC. Vos masques restent privés, seules les notes circulent.",
            ] },

            { h: "Ce que vous voyez" },
            { list: [
                "Une pastille bouclier **Confiance** avec une jauge de 5 crans donne le niveau du partageur : **Très fiable**, **Fiable**, **Correct**, **Nouveau**, **Douteux** ou **Pièges signalés**.",
                "Sur les **cartes du catalogue**, elle n'apparaît que pour **Douteux** et **Pièges signalés**, pour ne pas encombrer. Elle est aussi dans la **vue liste**, dans le **chat** et dans la **liste des connectés**.",
                "Sur la **fiche**, le bloc **Partageur** montre son niveau, « noté par N personnes » et un lien vers son profil.",
                "Le **profil** du partageur explique d'où vient le niveau : la part de chaque type d'avis, ses fiches les mieux et les moins bien notées. Il liste aussi **toutes ses fiches** et **les avis reçus** : un clic ouvre la fiche concernée. La fenêtre **« Comment c'est calculé »** détaille le calcul.",
                "Rappel : personne n'est noté directement, le niveau vient seulement des avis laissés sur ses fiches.",
                "Une **fiche vide** (ni description, ni image, ni infos) est rangée après les fiches complètes. Si un partageur qui n'est pas Fiable envoie surtout des fiches vides, un avertissement **« Fiches vides »** s'affiche. Sur une fiche vide, vous pouvez répondre **« Oui, c'est vrai »** ou **« Non, c'est faux »** : les « oui » baissent sa confiance, et si les « non » l'emportent, l'avertissement disparaît.",
                "Les fiches des partageurs mal notés sont toujours rangées **en bas** du catalogue. Dans **Réglages › Catalogue**, vous choisissez de cacher ceux signalés comme pièges, les douteux aussi, ou rien.",
            ] },
            { go: "Ouvrir Réglages › Catalogue", view: 'reglages', page: 's-catalogue' },
            { tip: "Laisser un avis honnête sur ce que vous téléchargez, bon ou mauvais, protège tout le réseau." },
        ],
    },
];
