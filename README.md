<p align="center">
  <a href="https://sillon.bideur.fr">
    <img src="site/apercu.png" alt="Sillon : découpe tes vinyles en pistes, copie tes CD et range les tags de ta musique. Linux, Windows, libre (MIT)." width="100%">
  </a>
</p>

<p align="center">
  <a href="https://github.com/bideur2006-code/sillon/releases/latest"><img alt="Dernière version" src="https://img.shields.io/github/v/release/bideur2006-code/sillon?style=flat-square&label=version&color=ff7a2e"></a>
  <img alt="Linux et Windows" src="https://img.shields.io/badge/Linux%20%C2%B7%20Windows-1c1a17?style=flat-square">
  <img alt="Écrit en Rust" src="https://img.shields.io/badge/Rust-natif-1c1a17?style=flat-square&logo=rust&logoColor=f1ede6">
  <a href="LICENSE"><img alt="Licence MIT" src="https://img.shields.io/badge/licence-MIT-1c1a17?style=flat-square"></a>
  <img alt="Vibe codé avec Claude Code" src="https://img.shields.io/badge/vibe%20cod%C3%A9%20avec-Claude%20Code-ff7a2e?style=flat-square">
</p>

<h3 align="center">
  <a href="https://github.com/bideur2006-code/sillon/releases/latest">Télécharger</a>
  &nbsp;·&nbsp;
  <a href="https://sillon.bideur.fr">Site du projet</a>
  &nbsp;·&nbsp;
  <a href="#ce-que-fait-sillon">Ce que fait Sillon</a>
  &nbsp;·&nbsp;
  <a href="#compiler">Compiler</a>
</h3>

<p align="center">
  Tu enregistres un vinyle en un seul long fichier ? Sillon le <b>découpe en pistes nommées</b>,<br>
  ajoute la pochette et range le tout dans <code>Artiste/Album/01 - Titre.mp3</code>.<br>
  Il <b>copie tes CD</b> en MP3 ou FLAC, reconnus sur MusicBrainz.<br>
  Et il remet les <b>bonnes métadonnées</b> dans le reste de ta musique.
</p>

<table>
  <tr>
    <td width="50%" valign="top" align="center">
      <img src="site/capture-decoupe.png" alt="Écran « Vérifie les coupes » : forme d'onde avec les repères A1, A2, A3, loupe sur la transition et liste des pistes avec leurs durées">
      <br><b>Découpe</b> : coupes placées automatiquement, ajustables à la loupe
    </td>
    <td width="50%" valign="top" align="center">
      <img src="site/capture-tags.png" alt="Mode Tags : chaque fichier est associé à sa piste avec disque, numéro, titre et artiste ; un fichier vide est signalé">
      <br><b>Tags</b> : chaque fichier associé à sa piste, rien n'est écrit sans ta confirmation
    </td>
  </tr>
</table>

> [!WARNING]
> **Projet « vibe codé ». Je ne suis pas développeur.** Sillon a été entièrement réalisé en *vibe coding* avec **[Claude Code](https://claude.com/claude-code)** (l'IA d'Anthropic) : j'ai décrit ce que je voulais et essayé le résultat, et **c'est Claude Code qui a écrit le code**, les tests et cette documentation.
>
> - Le code n'a **pas été relu par un développeur**.
> - Il est fourni **tel quel, sans aucune garantie** (voir la [licence](LICENSE)).
> - Le mode Tags **modifie tes fichiers** : fais d'abord un essai sur une copie, et garde une sauvegarde de ta musique.
> - Je ne pourrai pas forcément répondre aux questions techniques ni corriger les bugs. Les copies du projet (*forks*) et les améliorations sont les bienvenues.

---

## Télécharger

Dans les [**Releases**](https://github.com/bideur2006-code/sillon/releases/latest), pour processeur 64 bits Intel / AMD :

| Système | Fichier | Installation |
|---|---|---|
| **Debian 12+, Ubuntu 24.04+, Mint** | `sillon_…_amd64.deb` | `sudo apt install ./sillon_*_amd64.deb` |
| **Fedora** | `sillon-….x86_64.rpm` | `sudo dnf install ./sillon-*.x86_64.rpm` |
| **Windows 10 / 11** | `Sillon-…-windows-x64.exe` | double-clic, rien à installer |

> [!CAUTION]
> **Windows :** l'interface n'a **jamais été essayée sur Windows** (seul le démarrage du programme a été vérifié avec Wine). Le fichier n'est pas signé : « Informations complémentaires » puis « Exécuter quand même ».

## Ce que fait Sillon

### Découper un vinyle

1. Choisis **« Une face »** ou **« Disque entier »** (un fichier, ou un par face), et glisse tes MP3. Avec un seul fichier, le moment où le disque a été retourné est trouvé automatiquement.
2. Cherche l'album, puis choisis la face ou le disque enregistré.
3. Les coupes sont placées automatiquement (voir [comment](#comment-les-coupes-sont-placées)).
4. Corrige au besoin avec la loupe : <kbd>←</kbd> <kbd>→</kbd> 0,1 s, <kbd>Maj</kbd>+<kbd>←</kbd> <kbd>→</kbd> 1 s, <kbd>Espace</kbd> pour écouter, <kbd>Entrée</kbd> pour valider.
5. Enregistre dans ton dossier de musique (`Artiste/Album/01 - Titre.mp3` + `cover.jpg`) ou en zip. Le MP3 est découpé **sans réencodage**.

### Copier un CD

1. Mets un CD audio dans le lecteur (interne ou USB), choisis-le et clique sur **« Lire le CD »**.
2. Sillon calcule l'**identifiant du disque** et le cherche sur **MusicBrainz** : l'édition exacte est prise directement. Sinon, choisis parmi les éditions proposées, cherche l'album par son nom ou remplis à la main. Un lien permet d'**ajouter le CD à MusicBrainz** s'il n'y est pas encore.
3. Vérifie les titres, l'artiste, l'année, la pochette, et décoche les pistes à ne pas copier.
4. Choisis le format : **MP3 320 kb/s**, **MP3 VBR V0** ou **FLAC** (sans perte).
5. **« Copier le CD »** : chaque piste est lue puis encodée pendant que le lecteur lit la suivante, et rangée dans ton dossier de musique (`Artiste/Album/01 - Titre.mp3` + `cover.jpg`, `2-01 - …` pour un album en plusieurs disques), avec tous les tags (ISRC et identifiant MusicBrainz compris).

Une lecture ratée (rayure) est retentée, puis secteur par secteur ; un secteur vraiment illisible devient un très court silence et la piste est signalée. Les MP3 contiennent l'en-tête LAME : la lecture enchaîne les pistes **sans blanc**.

> [!NOTE]
> **Limites :** pas de correction du décalage propre à chaque lecteur ni de vérification AccurateRip (la copie est fidèle à ce que renvoie le lecteur) ; le silence caché avant la piste 1 n'est pas copié. Sous **Windows**, la copie de CD n'a **jamais été essayée** sur un vrai lecteur.

### Taguer des fichiers

1. Choisis **des fichiers** ou **un dossier** (sous-dossiers compris), ou glisse-les dans la fenêtre. Plusieurs albums se traitent un par un.
2. Cherche l'album (la recherche est préremplie), colle un lien Discogs / MusicBrainz, ou choisis **« Remplir à la main »**.
3. Chaque fichier est associé à sa piste d'après son titre, sa durée et son numéro. Les cas douteux sont signalés **« À vérifier »**.
4. Rien n'est modifié avant ta confirmation.

**Formats :** MP3 · FLAC · M4A/M4B · OGG · Opus · WAV

<details>
<summary><b>Champs écrits, sécurité des fichiers et limites</b></summary>

**Champs écrits :** titre, artiste, artiste de l'album, album, année, genre, numéro et total des pistes et des disques, label, référence catalogue, code-barres, ISRC (quand MusicBrainz le connaît), compilation, identifiant MusicBrainz, pochette. La disponibilité dépend de la fiche.

**Sécurité des fichiers :**
- le son n'est pas réencodé ;
- un champ vide ne change rien ; commentaires, paroles et champs inconnus sont conservés ;
- chaque fichier est relu et contrôlé avant de remplacer l'original, d'un seul coup ;
- ⚠ **il n'y a pas de bouton « Annuler »** : les anciennes valeurs remplacées sont perdues.

**Limites :** en mode Tags, les MP3 sont écrits en ID3v2.4, que certains vieux lecteurs lisent mal ; Sillon ne renomme pas les fichiers ; au plus 20 000 fichiers par dossier.
</details>

## Comment les coupes sont placées

```mermaid
flowchart LR
    A["Enregistrement<br>du vinyle"] --> B["Début et fin retirés"]
    A --> C["Moments calmes<br>suivis d'une reprise"]
    A --> D["Durées attendues<br>de l'album"]
    A --> E["Extraits Apple Music<br>+ vitesse de la platine"]
    A --> F["Changement d'harmonie<br>(enchaînements)"]
    B & C & D & E & F --> G["Repères proposés"]
    G -->|"loupe, si besoin"| H["Pistes MP3<br>sans réencodage"]
```

Plusieurs indices se recoupent : les silences seuls ne suffisent pas sur un disque où les morceaux s'enchaînent. La comparaison avec les extraits Apple Music mesure aussi la vitesse réelle de la platine, et le changement d'harmonie repère les transitions sans blanc.

## Rapide et léger

| | |
|---|---|
| **Un seul programme natif** | ni Electron, ni navigateur embarqué |
| **Paquets de 7 à 14 Mo** | environ 100 à 127 Mo pour l'ancienne version Electron |
| **Analyse d'un enregistrement de 14 min** | environ **0,3 s** sur un processeur à 16 fils, calculs répartis sur tous les cœurs |
| **Placement des coupes** | quelques millisecondes |

## En ligne de commande

```bash
sillon face-a.mp3                 # découpe
sillon --tags ~/Musique/Album     # mode Tags sur un dossier
sillon --cd                       # copie de CD
```

## Recherche des albums

Aucun compte n'est nécessaire : la recherche passe par **MusicBrainz**. Un lien Discogs collé est lui aussi relu sur MusicBrainz (grâce aux liens que MusicBrainz garde vers Discogs).

*Facultatif :* depuis fin 2026, **Discogs refuse toute requête sans compte**. Pour lire Discogs directement, crée un compte gratuit, génère un **token personnel** (Paramètres → Développeurs) et colle-le dans **Réglages** (en haut à droite) : Sillon le vérifie et le garde. Ce token **n'expire pas** ; il ne change que si tu le régénères sur Discogs. La variable d'environnement `SILLON_DISCOGS_TOKEN` marche aussi.

Les paquets des releases contiennent en plus la clé de l'**application Discogs « Sillon »** : la recherche Discogs y marche sans compte. Cette clé n'est **pas dans le code source** : `build/paquets.sh` la lit dans `~/.config/sillon-compilation/discogs.env` (`SILLON_DISCOGS_CLE=…`, `SILLON_DISCOGS_SECRET=…`) et l'intègre brouillée au programme. Une version compilée sans ce fichier passe par MusicBrainz. Les données d'albums viennent de Discogs ou de MusicBrainz, comme indiqué sur chaque fiche.

## Vie privée

**L'audio reste sur ton ordinateur.** Sillon envoie seulement les recherches d'albums (pour un CD : son identifiant et la durée de ses pistes) et le téléchargement des pochettes aux services listés dans [LICENCES-TIERCES.md](LICENCES-TIERCES.md). Les réglages (dossier de musique, langue, token Discogs éventuel) sont dans `~/.config/sillon/` (Linux) ou `%APPDATA%\sillon\` (Windows).

## Compiler

<details>
<summary><b>Dépendances, compilation et paquets</b></summary>

Sur **Fedora** :

```bash
sudo dnf install cargo gcc pkgconf-pkg-config alsa-lib-devel binutils rpm-build
```

Sur **Debian / Ubuntu** : `sudo apt install build-essential pkg-config libasound2-dev`, avec [Rust](https://rustup.rs/) installé.

Puis :

```bash
cargo run --release       # lancer l'application
cargo test                # tests
build/paquets.sh          # paquets/ : .deb, et .rpm si rpmbuild est installé
```

**Version Windows** (depuis Linux, facultatif) : sur Fedora, `sudo dnf install mingw64-gcc rust-std-static-x86_64-pc-windows-gnu` ; avec rustup, installer MinGW puis `rustup target add x86_64-pc-windows-gnu`. `build/paquets.sh` crée alors aussi le `.exe`.

La version Linux exige une bibliothèque C au moins aussi récente que celle de la machine qui l'a compilée : pour des paquets destinés à d'anciennes distributions, compiler sur la plus ancienne.
</details>

<details>
<summary><b>Organisation du code</b></summary>

| Fichier | Rôle |
|---|---|
| `src/ui/` | interface (egui) : découpe, éditeur des coupes, copie de CD, tags, recherche, pochette |
| `src/mp3.rs` | découpe MP3 sans perte |
| `src/audio.rs` | décodage, rééchantillonnage, lecture |
| `src/detect.rs` | détection des coupes |
| `src/fingerprint.rs`, `reference.rs` | comparaison avec les extraits Apple Music |
| `src/tags/` | mode Tags : écriture contrôlée, association, fichiers |
| `src/cd/` | copie de CD : lecteurs Linux et Windows, identifiant MusicBrainz, lecture avec reprises, encodage MP3 (LAME) / FLAC |
| `src/discogs.rs`, `musicbrainz.rs`, `cover.rs` | albums et pochettes |
| `src/tracklist.rs`, `export.rs` | faces, disques, export |
| `tests/` | tests |
| `site/` | page web du projet ([sillon.bideur.fr](https://sillon.bideur.fr)) : fichiers statiques, à copier tels quels sur un serveur web |

**Essais sans lecteur de CD :** `SILLON_CD_SIMULE=1 cargo run` ajoute un « lecteur simulé » (un vrai CD connu de MusicBrainz, des notes à la place de la musique). `SILLON_CD_SIMULE=auto,copie,lent` lit et copie tout seul ; `SILLON_CAPTURE=ecran.png` (avec `SILLON_CAPTURE_DELAI` en secondes) enregistre la fenêtre puis quitte.

La version 1.x (Electron) reste consultable dans l'historique Git et dans la release [v1.4.0](https://github.com/bideur2006-code/sillon/releases/tag/v1.4.0).
</details>

## In English

**Sillon** splits a vinyl recording into named tracks (lossless MP3 cutting, automatic cut detection, cover art), rips audio CDs to MP3 or FLAC (MusicBrainz disc ID lookup, full tags, cover) and writes correct metadata into your audio files (MP3, FLAC, M4A, OGG, Opus, WAV). Native Rust app for Linux and Windows, MIT licence.
*This project was entirely “vibe coded” with Claude Code. I am not a developer. No warranty.* More on [sillon.bideur.fr](https://sillon.bideur.fr).

## Licence

[MIT](LICENSE) : chacun peut utiliser, modifier et partager le code, en gardant la mention de licence. Les bibliothèques gardent la leur : voir [LICENCES-TIERCES.md](LICENCES-TIERCES.md).

<p align="center">
  <img src="assets/logo.svg" alt="" width="56"><br>
  <sub>Sillon · vibe codé avec <a href="https://claude.com/claude-code">Claude Code</a></sub>
</p>
