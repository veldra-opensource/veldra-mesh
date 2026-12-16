# Journal des modifications · Changelog

Chaque PR ajoute sa ligne sous « Non publié », en français puis en anglais.
À la sortie d'une version, ce bloc devient le titre de la version.
Each PR adds its line under "Unreleased", in French then English.
On release, that block becomes the version heading.

## Non publié · Unreleased

### Nouveautés · New
- 🇫🇷 Communauté › Forum, modéré sans modérateur : sujets par catégorie et réponses en fil, bouton « Utile » (un simple merci, sans effet sur la Confiance ni le masquage). Un message signalé par au moins 3 personnes pesant 3 selon leur Confiance se replie pour tous, sans jamais être supprimé (« Afficher quand même », rangé en bas). Petit calcul anti-spam à chaque message, quota pour les comptes neufs (5, puis 10, puis 20 par jour, illimité dès le 8e jour), anti-spam automatique qui baisse le niveau sur le forum. Ma modération : filtre perso (personnes bloquées, mots, comptes douteux ou neufs) et listes de masquage signées à suivre ou à publier. Un sujet sans réponse pendant 90 jours n'est plus relayé (#230).
- 🇬🇧 Community › Forum, moderated without moderators: topics by category and threaded replies, a "Useful" button (just a thank-you, no effect on Trust or folding). A post reported by at least 3 people weighing 3 by their Trust folds for everyone, never deleted ("Show anyway", kept at the bottom). A small anti-spam computation for each post, a quota for new accounts (5, then 10, then 20 a day, unlimited from day 8), automatic anti-spam that lowers the forum level. My moderation: personal filter (blocked people, words, doubtful or new accounts) and signed masking lists to follow or publish. A topic with no reply for 90 days is no longer relayed (#230).
- 🇫🇷 Demandes : un « Je l'ai » donné par erreur (mauvais film) s'annule avec le bouton « Annuler « Je l'ai » » de la demande ; le partage n'est plus relié à l'œuvre. La fenêtre « Je l'ai » rappelle que le film doit d'abord être dans « Mes partages » (#226).
- 🇬🇧 Requests: an "I have it" given by mistake (wrong film) is undone with the request's "Cancel I have it" button; the share is no longer linked to the work. The "I have it" window reminds that the film must first be in "My shares" (#226).

- 🇫🇷 Fiches vides : une fiche sans description, sans image et sans infos passe après les fiches complètes. Un partageur qui n'est pas Fiable et envoie surtout des fiches vides reçoit un avertissement « Fiches vides ». Sur une fiche vide, chacun peut répondre « Oui, c'est vrai » ou « Non, c'est faux » : les « oui » baissent sa confiance, et si les « non » l'emportent, l'avertissement disparaît. Le profil du partageur montre toutes ses fiches et les avis reçus, et un clic ouvre la fiche concernée (#29).
- 🇬🇧 Bare listings: a listing with no description, picture or details comes after the complete ones. A sharer who is not Reliable and mostly sends bare listings gets a "Bare listings" warning. On a bare listing, everyone can answer "Yes, it is" or "No, it is not": "yes" lowers their trust, and if "no" wins, the warning goes away. The sharer's profile shows all their listings and the reviews they received, and a click opens that listing (#29).
- 🇫🇷 Serveur autonome : un serveur Docker, NAS ou Linux s'installe et se règle entièrement depuis sa page web, sans l'appli. Premier démarrage en 4 étapes (compte créé sur la page, sauvegarde `.veldra` restaurée ou appli reliée par un code à 6 chiffres ; dossiers ; ressources et veille ; accès et mises à jour), puis Réglages › Ce serveur (mêmes onglets que Réglages › Serveur de l'appli, compte, « Relier une appli », alertes dans la cloche et vers ntfy, Gotify, Discord ou Telegram). Chat, messages, avis, suivi des séries, clés d'API et choix des dossiers du serveur marchent aussi sur la page ; le mot de passe n'y circule jamais en clair.
- 🇬🇧 Standalone server: a Docker, NAS or Linux server is installed and set up entirely from its web page, without the app. First start in 4 steps (account created on the page, `.veldra` backup restored or app linked with a 6-digit code; folders; resources and sleep; access and updates), then Settings › This server (same tabs as the app's Settings › Server, account, "Link an app", alerts in the bell and to ntfy, Gotify, Discord or Telegram). Chat, messages, reviews, series tracking, API keys and picking the server's folders also work on the page; the password never travels in clear.
- 🇫🇷 Page web du serveur autonome, comme l'appli : lecteur intégré et lecture pendant le téléchargement, envoi vers une télé, fonds, captures et plugins de la boutique, protection contre les virus, « Créer ma clé » (le site s'ouvre dans un nouvel onglet), « Ouvrir le dossier » et choix d'un fichier parcourent les dossiers du serveur, et l'icône de l'appli dans l'onglet du navigateur.
- 🇬🇧 Standalone server web page, like the app: built-in viewer and playback during a download, casting to a TV, Shop backgrounds, screenshots and plugins, virus protection, "Create my key" (the site opens in a new tab), "Open the folder" and choosing a file browse the server's folders, and the app's icon in the browser tab.
- 🇫🇷 Appli : Réglages › Serveur › Ajouter › « J'ai un code » relie un serveur sans recopier de jeton ; face à un serveur autonome, l'appli demande quel compte garder.
- 🇬🇧 App: Settings › Server › Add › "I have a code" links a server without copying a token; with a standalone server, the app asks which account to keep.
- 🇫🇷 Linux sans Docker : script d'installation qui vérifie la signature, crée l'utilisateur `veldra` et un service systemd, se met à jour comme Docker ; script de désinstallation ([docs/DOCKER.md](docs/DOCKER.md)).
- 🇬🇧 Linux without Docker: install script that checks the signature, creates the `veldra` user and a systemd service, updates itself like Docker; uninstall script ([docs/DOCKER.md](docs/DOCKER.md)).
- 🇫🇷 Réglages › À propos, dans l'appli et sur la page web : versions, canal, date de compilation, commit, système, « Rechercher une mise à jour », liens du projet (code source, notes de version, « Signaler un problème » pré-rempli, feuille de route, étoile, copie de secours) et un bloc « Infos pour un signalement » à copier, sans donnée personnelle.
- 🇬🇧 Settings › About, in the app and on the web page: versions, channel, build date, commit, system, "Check for an update", project links (source code, release notes, pre-filled "Report a problem", roadmap, star, backup copy) and an "Info for a report" block to copy, with no personal data.
- 🇫🇷 Fiche : bouton « Proposer la suppression » tout en bas, avec une raison (faux, virus ou piège, spam, contenu choquant). Une seule voix ne change rien : dès que 3 personnes sont d'accord (le partageur ne compte pas, les comptes tout neufs comptent peu), la fiche est masquée pour tout le monde : catalogue, accueil, alertes et Torznab. Elle n'est pas effacée : son nom exact de torrent ou son empreinte la retrouvent. Chaque vote est signé, circule entre les Veldra comme un avis et peut être retiré (#229).
- 🇬🇧 Listing: "Propose removal" button at the very bottom, with a reason (fake, virus or trap, spam, shocking content). A single voice changes nothing: once 3 people agree (the sharer does not count, brand-new accounts weigh little), the listing is masked for everyone: catalogue, home page, alerts and Torznab. It is not deleted: its exact torrent name or fingerprint still finds it. Each vote is signed, travels between Veldras like a review and can be withdrawn (#229).

- 🇫🇷 Fiches vides : une fiche sans description, sans image et sans infos passe après les fiches complètes. Un partageur qui n'est pas Fiable et envoie surtout des fiches vides reçoit un avertissement « Fiches vides ». Sur une fiche vide, chacun peut répondre « Oui, c'est vrai » ou « Non, c'est faux » : les « oui » baissent sa confiance, et si les « non » l'emportent, l'avertissement disparaît. Le profil du partageur montre toutes ses fiches et les avis reçus, et un clic ouvre la fiche concernée (#29).
- 🇬🇧 Bare listings: a listing with no description, picture or details comes after the complete ones. A sharer who is not Reliable and mostly sends bare listings gets a "Bare listings" warning. On a bare listing, everyone can answer "Yes, it is" or "No, it is not": "yes" lowers their trust, and if "no" wins, the warning goes away. The sharer's profile shows all their listings and the reviews they received, and a click opens that listing (#29).


### Corrections · Fixes
- 🇫🇷 Serveur Docker / NAS : sa page web propose aussi « Proposer la suppression » et « Fiche vide ? » sur une fiche, comme l'application
- 🇬🇧 Docker / NAS server: its web page also offers "Propose removal" and "Bare listing?" on a listing, like the app
- 🇫🇷 Catalogue : une fiche dont la dernière vérification trouve 0 source n'est plus affichée, même si elle a été vue en ligne il y a quelques minutes ou si un autre Veldra la dit en ligne ; elle est revérifiée une heure plus tard et revient dès qu'une source réapparaît.
- 🇬🇧 Catalogue: a listing whose last check finds 0 sources is no longer shown, even if it was seen online a few minutes ago or another Veldra says it is online; it is checked again an hour later and comes back as soon as a source reappears.
- 🇫🇷 Anti-spam : une demande datée dans le futur est refusée (elle ne disparaissait jamais) ; le chat limite chaque personne à 5 messages par minute et à un tiers de l'historique d'un salon (une seule personne ne peut plus effacer la discussion) ; des salons inventés en masse ne bloquent plus l'ouverture d'un nouveau salon ; le résumé et l'affiche ajoutés à la fiche d'un autre sont choisis selon l'accord et la confiance, plus selon la date (un inconnu ne peut plus remplacer un résumé par une pub) (#233).
- 🇬🇧 Anti-spam: a request dated in the future is refused (it never went away); the chat limits each person to 5 messages a minute and a third of a room's history (one person can no longer wipe the discussion); mass made-up rooms no longer stop a new room from opening; the summary and poster added to someone else's listing are chosen by agreement and trust, no longer by date (a stranger can no longer replace a summary with an ad) (#233).
- 🇫🇷 Anti-spam (suite) : les clés toutes neuves pèsent moins et cèdent leur place en premier (avis : 50 places sur 300 au plus pour elles, compléments, demandes) ; une même adresse n'apporte plus que 100 nouvelles clés de partage par jour (sauf à la première installation) et 4 services dans « Présents sur le réseau » ; les avis, résumés ajoutés et demandes contenant un lien, un téléphone ou un compte Telegram sont refusés ; le titre et l'affiche d'une demande sont ceux de la majorité des demandeurs (#233).
- 🇬🇧 Anti-spam (continued): brand-new keys weigh less and give way first (reviews: at most 50 of the 300 places for them, complements, requests); one address no longer brings more than 100 new sharing keys a day (except on a fresh install) nor more than 4 services in "Present on the network"; reviews, added summaries and requests carrying a link, a phone number or a Telegram account are refused; the title and poster of a request are those of most requesters (#233).
- 🇫🇷 Anti-spam (revue) : un même bloc d'adresses ne remplit plus « Présents sur le réseau » (512 personnes au plus, et un nouveau venu d'ailleurs passe toujours) ; la recherche chez les pairs compte aussi les nouvelles clés par origine ; les pairs Iroh sont comptés chacun à part et non plus ensemble ; une installation neuve ne reste sans limite que pendant sa première heure (#240).
- 🇬🇧 Anti-spam (review): one address block no longer fills "Present on the network" (512 people at most, and a newcomer from elsewhere always gets in); searching peers also counts new keys per origin; Iroh peers are counted one by one instead of together; a fresh install stays unlimited only for its first hour (#240).

### Corrections · Fixes
- 🇫🇷 Fiche, bloc « Sécurité des fichiers » : la ligne Partageur affiche « Nouveau partageur, pas encore d'avis » (et les niveaux « Très fiable » et « Avis partagés ») au lieu d'un code brut, dans les 6 langues (#212).
- 🇬🇧 Listing, "File safety" box: the Sharer line shows "New sharer, no reviews yet" (and the "Very reliable" and "Mixed reviews" levels) instead of a raw code, in all 6 languages (#212).

### Corrections · Fixes
- 🇫🇷 Catalogue : une fiche reçue d'un autre Veldra dont le titre se résume au nom du logiciel (« Veldra », « Veldra Mesh », « VELDRA 1080p »…) n'est plus affichée ni retransmise ; celles déjà reçues sont retirées une fois en arrière-plan. Les vrais titres qui contiennent le mot restent (#228).
- 🇬🇧 Catalogue: a listing received from another Veldra whose title is only the software's name ("Veldra", "Veldra Mesh", "VELDRA 1080p"…) is no longer shown nor passed on; those already received are removed once in the background. Real titles containing the word stay (#228).

- 🇫🇷 Catalogue : la croix du bandeau « Import des sources » propose aussi 48 h et « Pour toujours ». Réglages › Scan a un interrupteur pour le réafficher (#225).
- 🇬🇧 Catalogue: the cross on the "Source import" banner also offers 48 h and "For good". Settings › Scan has a switch to show it again (#225).

### Corrections · Fixes
- 🇫🇷 Catalogue : un bandeau explique aux nouveaux utilisateurs, les premiers jours, que les œuvres d'Archive.org s'affichent d'abord et que les fiches des autres Veldra arrivent ensuite toutes seules (avec le nombre de Veldra joints). Dans Filtres › Provenance, tout est coché par défaut, et les cases « Autres Veldra », « Avec affiche » et « Avec résumé » affichent de nouveau leur nom (#227).
- 🇬🇧 Catalogue: for the first days, a banner tells newcomers that Archive.org works show up first and that the other Veldra listings arrive on their own afterwards (with how many Veldra are reached). In Filters › Origin everything is ticked by default, and the "Other Veldras", "With poster" and "With summary" chips show their name again (#227).

### Projet · Project
- 🇫🇷 Notes de version : chaque version publiée sur GitHub (application et serveur) commence par ce qui a changé, en français puis en anglais, repris de ce journal.
- 🇬🇧 Release notes: every version published on GitHub (app and server) starts with what changed, in French then English, taken from this changelog.

## v0.3.17 · 2026-12-14

### Corrections · Fixes
- 🇫🇷 Catalogue : la construction des nouveaux index réessaie quand la base est occupée et rafraîchit les statistiques ; la première page ne reste plus « occupée » après la mise à jour (#223).
- 🇬🇧 Catalogue: the new index build retries when the database is busy and refreshes the statistics; the first page no longer stays busy after the update (#223).

## v0.3.16 · 2026-12-13

### Nouveautés · New
- 🇫🇷 Accueil : nouveau tableau de bord, qui montre d'un coup d'œil les séries suivies (et les prochains épisodes), les notifications, les objectifs de partage, les saisons à compléter, les doublons, les demandes et quelques applis. « Retourner au bureau » ouvre le bureau habituel, qui a en haut un bouton « Retour à l'accueil » ; la dernière vue choisie est gardée sur le PC.
- 🇬🇧 Home: new dashboard showing at a glance the followed series (and next episodes), notifications, sharing goals, seasons to complete, duplicates, requests and a few apps. "Back to the desktop" opens the usual desktop, which has a "Back to Home" button at its top; the last view chosen is kept on the PC.
- 🇫🇷 Wiki : trois guides sur la sécurité, « Comment Veldra Mesh vous protège » (compte, fiches signées, anti-spam, ce qui est chiffré ou non, mises à jour vérifiées), « Éviter les faux fichiers et les virus » et « Avis et confiance des partageurs ».
- 🇬🇧 Wiki: three security guides, "How Veldra Mesh protects you" (account, signed listings, anti-spam, what is and is not encrypted, verified updates), "Avoid fake files and viruses" and "Reviews and sharer trust".
- 🇫🇷 Protection contre les virus dans les programmes et archives téléchargés (1re étape, sur ce PC) : empreinte SHA-256 vérifiée sur VirusTotal, MalwareBazaar et la liste des logiciels connus (seule l'empreinte est envoyée, jamais le fichier), analyse par Windows Defender ou ClamAV à la fin du téléchargement, signature Authenticode, repérage des pièges (double extension, raccourci .lnk, programme minuscule dans un gros torrent, archive à mot de passe avec un .txt, programme dans un film). Un virus trouvé met le téléchargement en pause et empêche de l'ouvrir. Encart « Sécurité » sur la fiche, nouvelle page Réglages › Protection. Chaque utilisateur apporte sa propre clé gratuite VirusTotal / abuse.ch : Veldra Mesh n'en fournit aucune (#212).
- 🇬🇧 Protection against viruses in downloaded programs and archives (first step, on this PC): SHA-256 fingerprint checked on VirusTotal, MalwareBazaar and the known-software list (only the fingerprint is sent, never the file), Windows Defender or ClamAV scan at the end of the download, Authenticode signature, trap detection (double extension, .lnk shortcut, tiny program in a big torrent, password archive with a .txt, program inside a film). A virus found pauses the download and blocks opening it. "Security" box on the listing, new Settings › Protection page. Each user brings their own free VirusTotal / abuse.ch key: Veldra Mesh ships none (#212).
- 🇫🇷 Confiance des partageurs : un bouclier avec une jauge (Très fiable, Fiable, Correct, Nouveau, Douteux, Pièges signalés) sur les cartes du catalogue, la fiche et dans le chat. On ne note jamais une personne : le niveau vient seulement des avis laissés sur ses fiches. Son profil montre d'où vient le niveau, et une fenêtre explique le calcul (#29).
- 🇬🇧 Sharer trust: a shield with a gauge (Very reliable, Reliable, Fair, New, Doubtful, Traps reported) on catalogue cards, listings and in the chat. A person is never rated: the level only comes from the reviews left on their listings. Their profile shows where the level comes from, and a window explains the computation (#29).
- 🇫🇷 Présents sur le réseau (anciennement Contacts en ligne) : le panneau de droite, la page qu'il ouvre et le Maillage montrent aussi les personnes dont Veldra Mesh tourne avec l'appli fermée ; votre PC continue de vous annoncer après un redémarrage (#216).
- 🇬🇧 On the network (formerly Contacts online): the right panel, the page it opens and the Mesh also show people whose Veldra Mesh is running with the application closed; your PC keeps announcing you after a restart (#216).

### Corrections · Fixes
- 🇫🇷 Catalogue : le filtre « Afficher › Les autres » ne bascule plus sur « le service Veldra ne répond pas » ; il se calcule sur les index sans relire chaque fiche (90 s → 2 s sur un catalogue de 6 Go). « Mes fiches », « Mes sources », les tranches de taille et d'années ne relisent plus les fiches non plus. Au premier démarrage après la mise à jour, le catalogue construit ces index en arrière-plan (quelques minutes : 2 min 15 s pour 5 Go sur notre PC de test) ; pendant ce temps, la recherche marche mais la première page et ces filtres peuvent rester lents ou répondre « occupé » : il suffit de réessayer une fois les index finis (#217).
- 🇬🇧 Catalogue: the "Show › Others" filter no longer falls back to "the Veldra service does not answer"; it is computed on the indexes without re-reading each listing (90 s → 2 s on a 6 GB catalogue). "My listings", "My sources", size and year ranges no longer re-read the listings either. On the first start after the update, the catalogue builds these indexes in the background (a few minutes: 2 min 15 s for 5 GB on our test PC); meanwhile search works, but the first page and these filters may stay slow or answer "busy": just try again once the indexes are done (#217).
- 🇫🇷 Reconnaissance : les animes numérotés depuis le premier épisode (« One.Piece.E1175 », « Detective Conan - 1150 », « Episode 12 ») sont reconnus comme séries sur TMDB, avec le bon homonyme (l'anime One Piece et non la série de 2023) ; les fiches déjà rangées en film sont reclassées.
- 🇬🇧 Recognition: anime numbered from the first episode ("One.Piece.E1175", "Detective Conan - 1150", "Episode 12") are recognized as series on TMDB, with the right namesake (the One Piece anime, not the 2023 series); listings already filed as movies are refiled.
- 🇫🇷 Torznab : Prowlarr accepte maintenant Veldra Mesh comme indexeur ; une recherche sans mot renvoie les dernières fiches, comme un flux RSS (#209).
- 🇬🇧 Torznab: Prowlarr now accepts Veldra Mesh as an indexer; a search with no words returns the latest listings, like an RSS feed (#209).
- 🇫🇷 Catalogue : la recherche par années triée par titre est instantanée sur un gros catalogue (2,3 s → quelques ms sur 100 000 fiches) (#200).
- 🇬🇧 Catalogue: searching by years sorted by title is instant on a big catalogue (2.3 s → a few ms on 100,000 listings) (#200).
- 🇫🇷 Interface : le chat, la carte « Sources du catalogue » et les choix UPnP / source des mises à jour ne sont plus écrasés à côté du panneau de droite ; sur la page web d'un serveur, Torznab s'affiche après la connexion au lieu de « Session expirée » (#205, #206).
- 🇬🇧 Interface: the chat, the "Catalogue sources" card and the UPnP / update source choices are no longer squeezed next to the right panel; on a server's web page, Torznab shows after signing in instead of "Session expired" (#205, #206).

### Projet · Project
- 🇫🇷 Tests : tous les tests Linux tournent sur la machine de test (Debian sous WSL), un gros travail à la fois ; le cache de compilation repart à neuf à chaque travail, ce qui supprime les échecs « sccache server closed the connection ».
- 🇬🇧 Tests: every Linux test runs on the test machine (Debian in WSL), one heavy job at a time; the compile cache restarts with each job, which ends the "sccache server closed the connection" failures.
- 🇫🇷 Test visuel obligatoire avant toute fusion et toute version : toutes les pages et sections des réglages, en sombre et en clair, fenêtre large et étroite, comparées à des captures de référence relues, avec contrôle de la mise en page (panneau de droite, blocs CSS perdus) (#204).
- 🇬🇧 Required visual test before any merge and any release: every page and settings section, dark and light, wide and narrow window, compared with reviewed reference screenshots, with layout checks (right panel, lost CSS blocks) (#204).
- 🇫🇷 Chaîne de tests sur le PC de tests, une étape à la fois, chacune seulement si la précédente est verte : code et sécurité, installation et mise à jour, maillage de bout en bout (3 nœuds isolés d'Internet qui s'échangent fiche, messages et torrent), interface (Playwright, captures comparées), charge (100 000 fiches), Torznab contre un vrai Prowlarr, Linux réel (Debian, Ubuntu) ([tools/chain](tools/chain/README.md), #199).
- 🇬🇧 Test chain on the test PC, one stage at a time, each only when the previous one is green: code and security, install and update, mesh end to end (3 nodes cut off from the Internet exchanging a listing, messages and a torrent), interface (Playwright, compared screenshots), load (100,000 listings), Torznab against a real Prowlarr, real Linux (Debian, Ubuntu) ([tools/chain](tools/chain/README.md), #199).
- 🇫🇷 README : on annonce clairement une seule mise à jour par semaine, le week-end (samedi ou dimanche) : badge, bandeau sous les boutons de téléchargement, encadré dans « Installer », feuille de route.
- 🇬🇧 README: clearly announce a single update a week, at the weekend (Saturday or Sunday): badge, banner under the download buttons, note in "Install", roadmap.
- 🇫🇷 Calendrier : une mise à jour chaque week-end (samedi ou dimanche) au lieu de chaque samedi ; la 0.3.16 sort le week-end des 12 et 13 décembre.
- 🇬🇧 Calendar: one update every weekend (Saturday or Sunday) instead of every Saturday; 0.3.16 ships on the weekend of 12–13 December.

## v0.3.15 · 2026-12-10

### Corrections · Fixes
- 🇫🇷 Interface : le panneau de droite (réseau, contacts en ligne, téléchargements) réapparaît, ainsi que les animations et l'affichage adapté aux petites fenêtres, cassés par le passage du code en anglais (#203).
- 🇬🇧 Interface: the right panel (network, online contacts, downloads) is back, along with animations and the small-window layout, broken by the move to English code (#203).
- 🇫🇷 Partages : un fichier supprimé du dossier partagé (ex. `createNFO.bat`) n'est plus recréé, rempli de zéros, au démarrage suivant ; l'installateur Windows arrête aussi le service avant la mise à jour (#184).
- 🇬🇧 Shares: a file deleted from a shared folder (e.g. `createNFO.bat`) is no longer recreated, filled with zeros, on the next start; the Windows installer also stops the service before updating (#184).
- 🇫🇷 Sécurité : SQLite embarqué mis à jour (rusqlite 0.41, SQLite 3.54) contre une lecture de mémoire non initialisée avec un fichier -wal piégé (RUSTSEC-2026-0459) ; p521 mis à jour (fuite possible de clé privée, utilisé par le SSH du serveur) (#192).
- 🇬🇧 Security: bundled SQLite updated (rusqlite 0.41, SQLite 3.54) against an uninitialised memory read with a crafted -wal file (RUSTSEC-2026-0459); p521 updated (possible private key leak, used by the server's SSH) (#192).
- 🇫🇷 Sécurité : un plugin ne peut plus atteindre le prototype de son espace de stockage (clé `__proto__` ou `constructor`) ; le guide Docker échappe les barres obliques inverses des chemins dans le `compose.yaml` généré (alertes CodeQL).
- 🇬🇧 Security: a plugin can no longer reach the prototype of its storage (`__proto__` or `constructor` key); the Docker guide escapes backslashes of paths in the generated `compose.yaml` (CodeQL alerts).

### Projet · Project
- 🇫🇷 Sécurité : contrôles automatiques à chaque push (cargo audit, cargo deny, clippy strict, CodeQL, hadolint, trivy) et fuzzing des entrées réseau ; serde_json mis à jour (3 failles RustSec) ([docs/SECURITE.md](docs/SECURITE.md)).
- 🇬🇧 Security: automatic checks on every push (cargo audit, cargo deny, strict clippy, CodeQL, hadolint, trivy) and fuzzing of network inputs; serde_json updated (3 RustSec advisories) ([docs/SECURITE.en.md](docs/SECURITE.en.md)).
- 🇫🇷 Machine de test : un seul gros travail à la fois, de jour comme de nuit (verrou commun aux runners Windows et WSL).
- 🇬🇧 Test machine: one heavy job at a time, day and night (lock shared by the Windows and WSL runners).
- 🇫🇷 Copie de secours publique hors de GitHub : https://git.veldra.cc (code, dernières versions, issues ; mise à jour toutes les heures) (#185).
- 🇬🇧 Public backup copy outside GitHub: https://git.veldra.cc (code, latest builds, issues; updated every hour) (#185).
- 🇫🇷 Nouveau circuit de travail : tout est testé sur le Forgejo de travail et le PC Windows de tests avant GitHub, une seule PR par lot, environ une version par semaine ([docs/HOW-WE-WORK.md](docs/HOW-WE-WORK.md)).
- 🇬🇧 New workflow: everything is tested on the work Forgejo and the Windows test PC before GitHub, one PR per batch, about one release a week ([docs/HOW-WE-WORK.md](docs/HOW-WE-WORK.md)).
- 🇫🇷 Modèle d'issue « Retour utilisateur » (version, système, journal) et étiquettes de priorité (urgent, important, plus tard).
- 🇬🇧 "User feedback" issue template (version, system, log) and priority labels (urgent, important, later).
- 🇫🇷 Tests plus rapides sur nos machines : un commit déjà vert ou un push sans Rust ne relance pas les tests, cache de compilation partagé, tests Linux (Debian, Ubuntu) et analyses longues la nuit, deux travaux lourds au plus sur le PC de tests (#189).
- 🇬🇧 Faster CI on our machines: an already-green commit or a push without Rust changes skips the tests, shared build cache, Linux tests (Debian, Ubuntu) and long analyses at night, at most two heavy jobs on the test PC (#189).
- 🇫🇷 Le Forgejo de travail recopie les issues GitHub et tient une feuille de route Idées / Prévu / En cours / Fait, toutes les 30 minutes.
- 🇬🇧 The work Forgejo mirrors GitHub issues and keeps an Ideas / Planned / In progress / Done roadmap, every 30 minutes.
- 🇫🇷 Code en anglais : noms, fichiers, styles, clés de traduction et commentaires. L'interface reste traduite (fr, en…). Le README principal est en anglais, la version française est dans [README.fr.md](README.fr.md). La documentation technique est en anglais ([docs/ARCHITECTURE.md](docs/ARCHITECTURE.md), [CONTRIBUTING.md](CONTRIBUTING.md)). Les commits suivent Conventional Commits, et la couverture des tests est mesurée avec un seuil, les deux vérifiés par la CI. Rien ne change pour les versions installées : réseau, données et réglages restent compatibles (#186).
- 🇬🇧 Code in English: names, files, styles, translation keys and comments. The interface is still translated (fr, en…). The main README is in English, with the French version in [README.fr.md](README.fr.md). Technical docs are in English ([docs/ARCHITECTURE.md](docs/ARCHITECTURE.md), [CONTRIBUTING.md](CONTRIBUTING.md)). Commits follow Conventional Commits and test coverage is measured against a threshold, both checked in CI. Installed versions are unaffected: network, data and settings stay compatible (#186).

## v0.3.14 · 2026-12-09

- 🇫🇷 Torznab (Prowlarr, Radarr) : un film est retrouvé quel que soit son titre (chiffres romains ou arabes, français ou anglais via TMDB, IMDb), le bon film en tête (#178, #180, #181).
- 🇬🇧 Torznab (Prowlarr, Radarr): a film is found whatever its title (Roman or Arabic numerals, French or English through TMDB, IMDb), the right film first (#178, #180, #181).
- 🇫🇷 Tests : plus de découverte locale (LSD) dans le moteur torrent pendant les tests (#179).
- 🇬🇧 Tests: no local discovery (LSD) in the torrent engine during tests (#179).

## v0.3.13 · 2026-12-09

- 🇫🇷 Réglages › Serveur refait en onglets, avec le pare-feu du serveur (#176).
- 🇬🇧 Settings › Server redone as tabs, with the server firewall (#176).
- 🇫🇷 Torznab : bouton « Autoriser dans le pare-feu » quand le réseau local est ouvert (#174).
- 🇬🇧 Torznab: "Allow in firewall" button when the local network is open (#174).
- 🇫🇷 Téléchargements : les Veldra connectés sont interrogés quand personne n'est trouvé.
- 🇬🇧 Downloads: connected Veldra users are asked when nobody is found.
- 🇫🇷 Page web du serveur : « En ligne » et « Maillage » montrent les personnes vues par le serveur (#172).
- 🇬🇧 Server web page: "Online" and "Mesh" show the people the server sees (#172).

Versions précédentes : notes des [releases GitHub](https://github.com/Veldra-opensource/veldra-mesh/releases).
Earlier versions: see the [GitHub releases](https://github.com/Veldra-opensource/veldra-mesh/releases).
