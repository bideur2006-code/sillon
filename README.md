<p align="center">
  <img src="assets/logo.png" alt="Logo de Sillon" width="160">
</p>

<h1 align="center">Sillon</h1>

<p align="center">
  Découpe l'enregistrement d'un vinyle en pistes nommées, et remet les bonnes métadonnées
  dans tes fichiers audio.<br>
  Application native écrite en <b>Rust</b>, pour Linux et Windows.
</p>

<p align="center"><a href="https://sillon.bideur.fr"><b>sillon.bideur.fr</b></a></p>

> ## ⚠️ Projet « vibe codé »
>
> **Je ne suis pas développeur.** Ce projet a été entièrement réalisé en *vibe coding* avec
> **[Claude Code](https://claude.com/claude-code)** (l'IA d'Anthropic) : j'ai décrit ce que je
> voulais et essayé le résultat, et **c'est Claude Code qui a écrit le code**, les tests et
> cette documentation.
>
> - Le code n'a **pas été relu par un développeur**.
> - Il est fourni **tel quel, sans aucune garantie** (voir la [licence](LICENSE)).
> - Le mode Tags **modifie tes fichiers** : fais d'abord un essai sur une copie, et garde une
>   sauvegarde de ta musique.
> - Je ne pourrai pas forcément répondre aux questions techniques ni corriger les bugs.
>   Les copies du projet (*forks*) et les améliorations sont les bienvenues.

*This project was entirely “vibe coded” with Claude Code. I am not a developer. No warranty.*

## Télécharger

Dans les [**Releases**](https://github.com/bideur2006-code/sillon/releases/latest)
(processeur 64 bits Intel / AMD) :

| Système | Fichier | Installation |
|---|---|---|
| **Debian 12+, Ubuntu 24.04+, Mint** | `sillon_…_amd64.deb` | `sudo apt install ./sillon_*_amd64.deb` |
| **Fedora** | `sillon-….x86_64.rpm` | `sudo dnf install ./sillon-*.x86_64.rpm` |
| **Windows 10 / 11** | `Sillon-…-windows-x64.exe` | double-clic, rien à installer |

⚠ **Windows :** l'interface n'a **jamais été essayée sur Windows** (seul le démarrage du programme
a été vérifié avec Wine). Le fichier n'est pas signé : « Informations complémentaires » puis
« Exécuter quand même ».

## Ce que fait Sillon

### ✂ Découper un vinyle

1. Choisis **« Une face »** ou **« Disque entier »** (un fichier, ou un par face), et glisse tes
   MP3. Avec un seul fichier, le moment où le disque a été retourné est trouvé automatiquement.
2. Cherche l'album, puis choisis la face ou le disque enregistré.
3. Les coupes sont placées automatiquement : début et fin retirés, moments calmes suivis d'une
   reprise, durées attendues, comparaison avec les extraits Apple Music (qui mesure aussi la
   vitesse de la platine), enchaînements repérés par le changement d'harmonie.
4. Corrige au besoin avec la loupe (← → 0,1 s, Maj+← → 1 s, Espace pour écouter, Entrée pour
   valider).
5. Enregistre dans ton dossier de musique (`Artiste/Album/01 - Titre.mp3` + `cover.jpg`) ou en
   zip. Le MP3 est découpé **sans réencodage**.

### 🏷 Taguer des fichiers

1. Choisis **des fichiers** ou **un dossier** (sous-dossiers compris), ou glisse-les dans la
   fenêtre. Plusieurs albums se traitent un par un.
2. Cherche l'album (la recherche est préremplie), colle un lien Discogs / MusicBrainz, ou
   choisis **« Remplir à la main »**.
3. Chaque fichier est associé à sa piste d'après son titre, sa durée et son numéro. Les cas
   douteux sont signalés **« À vérifier »**.
4. Rien n'est modifié avant ta confirmation.

**Champs écrits :** titre, artiste, artiste de l'album, album, année, genre, numéro et total des
pistes et des disques, label, référence catalogue, code-barres, ISRC (quand MusicBrainz le
connaît), compilation, identifiant MusicBrainz, pochette. La disponibilité dépend de la fiche.

**Formats :** MP3, FLAC, M4A/M4B, OGG, Opus, WAV.

**Sécurité des fichiers :**
- le son n'est pas réencodé ;
- un champ vide ne change rien ; commentaires, paroles et champs inconnus sont conservés ;
- chaque fichier est relu et contrôlé avant de remplacer l'original, d'un seul coup ;
- ⚠ **il n'y a pas de bouton « Annuler »** : les anciennes valeurs remplacées sont perdues.

**Limites :** en mode Tags, les MP3 sont écrits en ID3v2.4, que certains vieux lecteurs lisent
mal ; Sillon ne renomme pas les fichiers ; au plus 20 000 fichiers par dossier.

## Performances

- Un seul programme natif : ni Electron, ni navigateur embarqué.
- Paquets de **7 à 14 Mo** (environ 100 à 127 Mo pour l'ancienne version Electron).
- Calculs répartis sur tous les cœurs : sur un processeur à 16 fils, l'analyse d'un
  enregistrement de 14 minutes a pris **environ 0,3 s**, et le placement des coupes quelques
  millisecondes.

## En ligne de commande

```bash
sillon face-a.mp3                 # découpe
sillon --tags ~/Musique/Album     # mode Tags sur un dossier
```

## Recherche des albums

Aucun compte n'est nécessaire : la recherche passe par **MusicBrainz**, puis charge la fiche
**Discogs** liée quand elle existe. *Facultatif :* la variable d'environnement
`SILLON_DISCOGS_TOKEN` (token personnel Discogs) active la recherche Discogs directe.

## Vie privée

L'audio reste sur ton ordinateur. Sillon envoie les recherches d'albums et le téléchargement des
pochettes aux services listés dans [LICENCES-TIERCES.md](LICENCES-TIERCES.md). Les réglages
(dossier de musique, langue) sont dans `~/.config/sillon/` (Linux) ou `%APPDATA%\sillon\`
(Windows).

## Compiler

Sur **Fedora** :

```bash
sudo dnf install cargo gcc pkgconf-pkg-config alsa-lib-devel binutils rpm-build
```

Sur **Debian / Ubuntu** : `sudo apt install build-essential pkg-config libasound2-dev`, avec
[Rust](https://rustup.rs/) installé.

Puis :

```bash
cargo run --release       # lancer l'application
cargo test                # tests
build/paquets.sh          # paquets/ : .deb, et .rpm si rpmbuild est installé
```

**Version Windows** (depuis Linux, facultatif) : sur Fedora,
`sudo dnf install mingw64-gcc rust-std-static-x86_64-pc-windows-gnu` ; avec rustup,
installer MinGW puis `rustup target add x86_64-pc-windows-gnu`. `build/paquets.sh` crée alors
aussi le `.exe`.

La version Linux exige une bibliothèque C au moins aussi récente que celle de la machine qui l'a
compilée : pour des paquets destinés à d'anciennes distributions, compiler sur la plus ancienne.

## Code

| Fichier | Rôle |
|---|---|
| `src/ui/` | interface (egui) : découpe, éditeur des coupes, tags, recherche, pochette |
| `src/mp3.rs` | découpe MP3 sans perte |
| `src/audio.rs` | décodage, rééchantillonnage, lecture |
| `src/detect.rs` | détection des coupes |
| `src/fingerprint.rs`, `reference.rs` | comparaison avec les extraits Apple Music |
| `src/tags/` | mode Tags : écriture contrôlée, association, fichiers |
| `src/discogs.rs`, `musicbrainz.rs`, `cover.rs` | albums et pochettes |
| `src/tracklist.rs`, `export.rs` | faces, disques, export |
| `tests/` | tests |
| `site/` | page web du projet ([sillon.bideur.fr](https://sillon.bideur.fr)) : fichiers statiques, à copier tels quels sur un serveur web |

La version 1.x (Electron) reste consultable dans l'historique Git.

## Licence

[MIT](LICENSE) : chacun peut utiliser, modifier et partager le code, en gardant la mention de
licence. Les bibliothèques gardent la leur : voir [LICENCES-TIERCES.md](LICENCES-TIERCES.md).
