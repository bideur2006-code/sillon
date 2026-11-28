<p align="center">
  <img src="assets/logo.png" alt="Logo de Sillon" width="160">
</p>

<h1 align="center">Sillon</h1>

> ## 📦 Branche `nodejs` : ancienne version (1.4.0)
>
> Version **Node.js / Svelte / Electron**, conservée telle quelle et **plus mise à jour**.
> La version actuelle, écrite en Rust, est sur la branche
> [`main`](https://github.com/bideur2006-code/sillon/tree/main).
> Paquets de cette ancienne version :
> [release v1.4.0](https://github.com/bideur2006-code/sillon/releases/tag/v1.4.0).

Découpe l'enregistrement d'un vinyle en pistes nommées, et remet les bonnes métadonnées dans
tes fichiers audio. Application de bureau pour Linux et Windows, ou page web locale.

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

## Ce que fait Sillon

### ✂ Découper un vinyle

Tu donnes le MP3 d'une face (ou d'un disque entier) enregistré sur ta platine ; Sillon retrouve
l'album, place les coupes entre les morceaux et exporte des pistes nommées et taguées, avec la
pochette. Le MP3 est découpé **sans réencodage**.

### 🏷 Taguer des fichiers

1. Choisis **des fichiers** ou **un dossier** (sous-dossiers compris). Un dossier qui contient
   plusieurs albums se traite album par album.
2. Cherche l'album (la recherche est préremplie), colle un lien Discogs / MusicBrainz, ou
   choisis **« Remplir à la main »**.
3. Chaque fichier est associé à sa piste d'après son titre, sa durée et son numéro. Les cas
   douteux sont signalés **« À vérifier »** ; tu peux changer la piste ou chaque champ.
4. Rien n'est modifié avant ta confirmation.

**Champs écrits :** titre, artiste, artiste de l'album, album, année, genre, numéro et total des
pistes, numéro et total des disques, label, référence catalogue, code-barres, code ISRC (quand
MusicBrainz le connaît), compilation, identifiant MusicBrainz de l'édition, pochette. La
disponibilité dépend de la fiche choisie.

**Formats :** MP3, FLAC, M4A/M4B, OGG, Opus, WAV.

**Sécurité des fichiers :**
- le son n'est pas réencodé ;
- un champ vide ne change rien ; commentaires, paroles et autres tags sont conservés ;
- chaque fichier est relu et contrôlé avant de remplacer l'original (dans l'application, le
  remplacement se fait d'un coup, jamais à moitié) ;
- ⚠ **il n'y a pas de bouton « Annuler »** : les anciennes valeurs remplacées sont perdues.

**Limites :** pas de pochette intégrée en WAV et Opus (une image `cover` peut être posée dans le
dossier) ; les MP3 sont écrits en ID3v2.4, que certains vieux lecteurs lisent mal ; au plus
5000 fichiers par dossier dans l'application ; Sillon ne renomme pas les fichiers en mode Tags.

## Installer

Il faut [Node.js](https://nodejs.org/) 24 ou plus récent.

```bash
npm install
npm run dev          # page web locale : http://localhost:5173
npm run app          # application de bureau sans l'empaqueter
```

Le mode Tags dans la page web demande Chrome ou Edge (les autres navigateurs ne peuvent pas
modifier des fichiers).

### Fabriquer l'application

```bash
npm run dist:linux   # release/ : AppImage + .tar.gz
npm run dist:rpm     # paquet Fedora (après dist:linux, demande rpmbuild)
npm run dist:deb     # paquet Debian / Ubuntu (après dist:linux)
npm run dist:win     # .exe portable pour Windows
```

- **Fedora :** `sudo dnf install ./release/sillon-*.x86_64.rpm`, puis Sillon est dans le menu.
- **Autres Linux :** l'AppImage (demande `libfuse2`) ou le `.tar.gz` à décompresser.
- **Windows :** le `.exe` portable n'a jamais été essayé sur un vrai Windows. Il n'est pas signé :
  « Informations complémentaires » puis « Exécuter quand même ».

## Recherche des albums

Aucun compte n'est nécessaire : la recherche passe par **MusicBrainz**, puis charge la fiche
**Discogs** liée quand elle existe. Les durées manquantes sont complétées par MusicBrainz ou
Apple Music.

*Facultatif :* un token personnel Discogs dans `src/config.ts` active la recherche Discogs
directe. **⚠ Ne publie jamais ce fichier avec ton token dedans.**

## Vie privée

L'audio reste sur ton ordinateur et n'est envoyé nulle part. Sillon envoie en revanche les
recherches d'albums et le téléchargement des pochettes aux services listés dans
[LICENCES-TIERCES.md](LICENCES-TIERCES.md).

## Découpe : comment ça marche

1. Choisis **« Une face »** ou **« Disque entier »** (un fichier, ou un par face). Avec un seul
   fichier, le moment où le disque a été retourné est trouvé automatiquement, et réglable.
2. Cherche l'album, puis choisis la face ou le disque enregistré.
3. Les coupes sont placées automatiquement : début et fin retirés, moments calmes suivis d'une
   reprise, durées attendues, comparaison avec les extraits Apple Music (qui mesure aussi la
   vitesse de la platine), enchaînements repérés par le changement d'harmonie.
4. Corrige au besoin avec la loupe (← → 0,1 s, Maj+← → 1 s, Espace pour écouter, Entrée pour
   valider).
5. Enregistre dans ton dossier de musique (`Artiste/Album/01 - Titre.mp3` + `cover.jpg`) ou en zip.

## Code

| Fichier | Rôle |
|---|---|
| `src/App.svelte` | assistant de découpe |
| `src/lib/TagsMode.svelte` | écran du mode Tags |
| `src/lib/tags/values.ts` | champs écrits, fusion avec les tags existants |
| `src/lib/tags/engine.ts` | lecture, écriture et contrôle des fichiers (TagLib) |
| `src/lib/tags/album.ts` | fiche d'album → pistes et champs communs |
| `src/lib/tags/match.ts` | association fichiers ↔ pistes |
| `src/lib/tags/access.ts` | choix et réécriture des fichiers |
| `src/lib/mp3.ts` | découpe MP3 sans perte |
| `src/lib/detect.ts` | détection des coupes |
| `src/lib/fingerprint.ts`, `reference.ts` | comparaison avec les extraits Apple Music |
| `src/lib/discogs.ts`, `musicbrainz.ts`, `cover.ts` | albums et pochettes |
| `src/lib/export.ts`, `folder.ts` | export des morceaux découpés |
| `electron/` | application de bureau |

```bash
npm test             # tests
npm run check        # vérification des types
npm run build        # version web dans dist/
```

## Licence

[MIT](LICENSE) : chacun peut utiliser, modifier et partager le code, en gardant la mention de
licence. Les composants tiers gardent la leur : voir [LICENCES-TIERCES.md](LICENCES-TIERCES.md).
