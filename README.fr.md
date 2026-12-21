<p align="center">
  <img src="icon/app_icon.png" alt="Icône d'Edictora" width="128">
</p>

# Edictora

[English](README.md) | [日本語](README.ja.md) | [简体中文](README.zh-CN.md) | [繁體中文](README.zh-TW.md) | [한국어](README.ko.md) | [Español](README.es.md) | Français | [Deutsch](README.de.md) | [Português (Brasil)](README.pt-BR.md)

**Un outil Windows qui lit, compare et met à jour en masse vos fiches du Chrome Web Store et des modules Firefox (AMO) (description, URL, etc.), à partir de fichiers sources conservés dans le dépôt de chaque extension.**

L'API publique du Chrome Web Store (CWS) (v2) ne permet ni de lire ni d'écrire les fiches de présentation, et Chrome n'autorise pas les extensions à agir sur les pages du CWS.
Edictora pilote donc une instance de Chrome dotée d'un profil dédié via le Chrome DevTools Protocol (CDP) et modifie le tableau de bord développeur avec les mêmes entrées qu'une personne.
Il s'exécute sous la forme d'un unique outil en ligne de commande (`edictora.exe`). Il est écrit en Rust et n'a besoin d'aucun environnement d'exécution comme .NET ou Node.js.

> [!IMPORTANT]
> Edictora dépend de la disposition du tableau de bord développeur. Il a été vérifié avec le tableau de bord affiché en **japonais**.
> Les tableaux de bord en anglais sont également reconnus, mais les libellés anglais à l'écran n'ont pas encore été vérifiés sur un écran réel.
> Si Edictora ne trouve pas un champ ou un bouton (par exemple après une refonte du tableau de bord), il s'arrête sans rien modifier.

## Fonctionnalités

- **pull** : lit les valeurs actuelles du tableau de bord (description, URL officielle, URL de la page d'accueil et URL d'assistance). Lecture seule.
- **diff** : affiche les différences avec vos fichiers sources. Lecture seule, et commande par défaut.
- **push** : réécrit uniquement les champs qui diffèrent, **les enregistre en brouillon**, puis recharge la page et compare les valeurs enregistrées à vos fichiers sources.
- **Images** : si un élément a `images` dans la configuration, `pull`, `diff` et `push` gèrent aussi ses images de fiche (icône de la boutique, captures d'écran, petite tuile promotionnelle et marquee). Limitez-les avec `--only text|images|privacy|distribution` et `--image-scope all|global|localized`.
- **Onglet Confidentialité** : si un élément a `privacy` dans la configuration, `pull`, `diff` et `push` gèrent aussi l'onglet « Confidentialité » du tableau de bord (Privacy practices : description de l'objectif unique, justification de chaque permission et déclaration d'utilisation des données). Limitez-les avec `--only privacy`. Enregistré uniquement comme brouillon ; jamais soumis à l'examen.
- **submit** : envoie un élément pour examen. Il ne modifie pas le paramètre « publier automatiquement après examen ».
- **create** : crée un nouvel article (brouillon) du CWS à partir d’un paquet (ZIP) ; exige `--package` et `--yes` ([Créer un nouvel article](#créer-un-nouvel-article-create)).
- **amo** : sans ouvrir Chrome, gère les fiches des modules Firefox via l'API v5 d'AMO (`amo pull` / `amo diff` / `amo push`, et de nouveaux modules avec `amo create` ; les écritures exigent exactement un `--item` et `--yes`).
- **api** : appelle directement l'API du Chrome Web Store sans ouvrir Chrome (envoi, publication, état, statistiques, etc. ; les écritures exigent `--yes`).
- **login** : ouvre Chrome avec le profil dédié pour que vous puissiez vous connecter vous-même à Google.
- **update** : télécharge et installe une version plus récente, s'il y en a une. Si vous avez installé Edictora avec Setup, la commande s'exécute aussi automatiquement à l'ouverture de votre session Windows ; la version Portable se met à jour manuellement avec `current\edictora.exe update`.

## Langue d'affichage

Les messages, les différences affichées et l'aide d'Edictora sont disponibles en neuf langues : japonais, anglais, chinois simplifié, chinois traditionnel, coréen, espagnol, français, allemand et portugais brésilien.

- Par défaut, Edictora détermine la langue dans cet ordre : la variable d'environnement `EDICTORA_LANGUAGE`, puis `LC_ALL`, `LC_MESSAGES` et `LANG` (les valeurs vides, `C` et `POSIX` sont ignorées), puis la langue d'affichage de Windows. Si aucune ne correspond à une langue prise en charge, il utilise l'anglais.
- Pour choisir explicitement une langue, définissez `EDICTORA_LANGUAGE` sur l'une des valeurs `ja`, `en`, `zh-CN`, `zh-TW`, `ko`, `es`, `fr`, `de` ou `pt-BR`. L'ancien nom `EDICTORA_LANG` est toujours lu, mais `EDICTORA_LANGUAGE` est prioritaire.
- `edictora mcp` répond toujours en anglais, quelle que soit la langue d'affichage, car les descriptions et les réponses de ses outils sont lues par des agents IA.
- Cela est indépendant de la langue du tableau de bord développeur (japonais ou anglais) et des `locales` de vos fiches.
- Les fichiers journaux sont destinés au dépannage par l'auteur, leurs messages fixes restent donc en japonais. Les messages d'erreur inclus dans le journal suivent la langue d'affichage.

## Installation et mise à jour

Exécutez `Edictora-win-Setup.exe` (un programme d'installation Velopack). Il s'installe dans `%LOCALAPPDATA%\Edictora` sans droits d'administrateur.

- Après l'installation, `edictora` fonctionne dans toute nouvelle fenêtre d'Invite de commandes ou de PowerShell, car Setup ajoute `%LOCALAPPDATA%\Edictora\current` au `Path` de votre utilisateur.
- À l'ouverture de votre session Windows, `edictora-updater.exe` s'exécute sans fenêtre. Si `https://edictora.kagayoi.com` propose une version plus récente, il la télécharge, vérifie sa taille et son hachage, puis l'installe.
  - Il est enregistré sous le nom `Edictora Updater` dans `Run` de HKCU ; vous pouvez donc le désactiver dans « Applications de démarrage » du Gestionnaire des tâches.
  - Le résultat est écrit dans le journal.
- Pour mettre à jour manuellement, exécutez `edictora update`. La commande rend compte sur la sortie d'erreur standard et se termine avec le code 0 si vous êtes déjà à jour ou si la mise à jour a démarré, et avec le code 1 en cas d'échec. Update.exe remplace les fichiers après la fermeture d'`edictora`.
- La version Portable (`Edictora-win-Portable.zip`) ne se met pas à jour automatiquement à l'ouverture de session et ne s'ajoute pas au `Path`. Pour la mettre à jour, exécutez `current\edictora.exe update` dans le dossier où vous l'avez extraite. Les exécutables compilés à partir des sources ne se mettent pas à jour eux-mêmes.
- Les mises à jour ne sont jamais appliquées pendant l'exécution de `login`, `pull`, `diff`, `push` ou `submit`. Edictora termine le téléchargement et applique la mise à jour plus tard.
  - Si vous lancez l'une de ces commandes pendant l'application d'une mise à jour, elle se termine avec le code 1 sans ouvrir Chrome. Patientez un instant, puis relancez-la.
  - Cela s'applique aussi une fois le processus de mise à jour terminé, jusqu'à ce qu'Update.exe ait fini de remplacer les fichiers.
- La désinstallation supprime `%LOCALAPPDATA%\Edictora` ainsi que les entrées `Run` et `Path`. Vos données (`%LOCALAPPDATA%\Edictora.Data`) et vos paramètres (`%APPDATA%\Edictora`) sont conservés ; supprimez-les vous-même si vous n'en avez plus besoin.

## Configuration requise

- Windows 10 ou Windows 11 (x86_64)
- Google Chrome. Edictora le trouve automatiquement, ou vous pouvez définir `chromePath` dans le fichier de configuration ou passer `--chrome`.
- Un compte développeur CWS
- Rust si vous compilez à partir des sources (fixé dans `rust-toolchain.toml`). Bun n'est nécessaire que si vous modifiez les scripts exécutés dans les pages.

## Utilisation

### 1. Écrire le fichier de configuration

L'emplacement par défaut est `%APPDATA%\Edictora\config.json` ; vous pouvez le changer avec `--config`.
Pour chaque élément, associez chaque locale à ses fichiers sources. **Les champs que vous omettez ne sont jamais lus, comparés ni écrits.**

```jsonc
{
  // Optional. Defaults to %LOCALAPPDATA%\Edictora.Data\chrome-profile
  "profileDir": "%LOCALAPPDATA%\\Edictora.Data\\chrome-profile",
  // Facultatif. E-mail du compte Google qui gère vos éléments CWS (ouvre le tableau de bord avec authuser ; s'arrête si le compte diffère)
  "googleAccount": "you@example.com",
  "items": [
    {
      "itemId": "abcdefghijklmnopabcdefghijklmnop",   // 32-character CWS item ID
      "name": "Replace Translator",                     // Optional (for display)
      "baseDir": "D:\\Dev\\ReplaceTranslator",          // Optional (base for relative paths; defaults to the config file's folder)
      "locales": {
        "en": {
          "description": {
            "file": "webstore/store-listing.en.txt",
            "sectionStart": "^■ Description",           // Start after this heading line
            "sectionEnd": "^■ Category"                 // Stop before this heading line
          },
          "homepageUrl": "https://example.com/",
          "supportUrl": "https://example.com/support"
        }
      }
    }
  ]
}
```

- Si vous indiquez uniquement `description.file`, le fichier entier sert de description.
- Lorsqu'une section est extraite, Edictora prend les lignes situées après le titre de début et avant le titre de fin. Il supprime les lignes vides au début et à la fin ainsi que les espaces en fin de ligne, et normalise les fins de ligne en `\n`. Si un titre est introuvable, il s'arrête avec une erreur.
- Un champ d'URL sans clé est ignoré. `""` signifie que le champ doit être vide. L'**URL de la page d'accueil (`homepageUrl`) est obligatoire pour l'envoi pour examen** : si elle est vide, le CWS refuse l'envoi. `submit` s'arrête avec une erreur dédiée, et `push` / `diff` avertissent lorsqu'elle est absente ou vide.
- Les clés inconnues (comme les fautes de frappe) sont des erreurs. Les commentaires et les virgules finales sont autorisés.

#### Catégorie (facultatif)

Ajoutez `category` à un élément pour lire, comparer et enregistrer la catégorie de la fiche (le champ « Catégorie » du tableau de bord, commun à toutes les langues). Écrivez une clé en minuscules. Comme pour tout autre champ, **si vous l'omettez, la catégorie n'est jamais modifiée**.

```jsonc
"category": "productivity"    // one of the keys below; leave it out to skip the category
```

- Clés : `productivity`, `communication`, `tools`, `developer_tools`, `workflow_and_planning`, `education`, `lifestyle`, `art_and_design`, `entertainment`, `games`, `shopping`, `social_networking`, `news_and_weather`, `well_being`, `household`, `travel`, `just_for_fun`, `make_chrome_yours`, `privacy_and_security`, `accessibility`, `functionality_and_ui`. Une clé inconnue est une erreur de configuration (code de sortie 2). « Aucune catégorie sélectionnée » ne peut pas être une valeur source.
- La catégorie est commune à toutes les langues : elle est donc lue et écrite une seule fois par élément (et non une fois par langue). Elle est incluse dans `--only text`, et `--locale` ne la restreint pas. `push --yes` ne l'écrit que si elle diffère, enregistre un brouillon, recharge et vérifie à nouveau.
- Un élément peut avoir `category` sans `locales` (catégorie uniquement).
- Ne fonctionne que lorsque le tableau de bord est affiché en japonais (les libellés anglais ne sont pas vérifiés).

#### Langue (articles sans `_locales`, facultatif)

Si le paquet n’a pas de `_locales`, la langue de la fiche se choisit dans le champ Langue du tableau de bord. Avec `language` sur l’article (une valeur d’option comme `ja`, `en` ou `en_US`), elle peut être lue, comparée et enregistrée en brouillon. **Sans elle, le champ n’est pas touché.**

```jsonc
"language": "ja"
```

- Elle fait partie de `--only text` et `--locale` ne la filtre pas. Si vous écrivez `locales`, seule cette même langue est admise (`en_US` correspond à `en-US`).
- `push` définit la langue avant la fiche. Elle ne s’applique pas aux articles avec `_locales` (arrêt sans rien modifier).
- Modification uniquement avec le tableau de bord en japonais.

#### Visibilité (facultatif)

Avec `visibility` (`public` ou `unlisted`) sur l’article, la visibilité de l’onglet Distribution peut être lue, comparée et enregistrée en brouillon. **Sans elle, rien n’est touché.** Les tarifs et les régions ne sont pas gérés. `private` n’est pas accepté (code de sortie 2). `--only distribution` permet de cibler. Fonctionne uniquement avec le tableau de bord en japonais.

#### Images de la fiche (facultatif)

Ajoutez `images` à un élément pour gérer ses images. Comme pour les autres champs, **les clés que vous n'écrivez pas ne sont jamais touchées**. Les chemins sont relatifs à `baseDir`.

```jsonc
"images": {
  "icon": "icons/icon-128.png",                             // 128x128 (a transparent PNG is allowed)
  "smallTile": "webstore/images/tile-small.png",            // 440x280
  "marquee": "webstore/images/tile-marquee.png",            // 1400x560
  "globalScreenshots": { "dir": "webstore/images/en" },     // or { "files": ["a.png", "b.png"] }
  "localizedScreenshots": {                                 // zh_CN = zh-CN
    "ja": { "dir": "webstore/images/ja" },
    "zh_CN": { "dir": "webstore/images/zh_CN" }
  }
}
```

- `dir` utilise les fichiers `screenshot-*.png` situés directement dans le dossier, par ordre de nom (1 à 5 fichiers). `files` utilise les fichiers dans l'ordre où vous les écrivez (1 à 5).
- Seul le PNG est pris en charge : 24 bits sans alpha, 1280x800 ou 640x400 pour les captures, 440x280 pour la petite tuile et 1400x560 pour le marquee. Edictora le vérifie, ainsi qu'une éventuelle image en double dans un même jeu, avant d'ouvrir Chrome (code de sortie 2). L'icône de la boutique (`icon`) fait exception : elle doit faire 128x128 et peut être un PNG transparent (RVB ou RVBA 8 bits). Elle est comparée alpha compris, en ignorant la couleur des pixels totalement transparents. Elle est commune à toutes les langues, donc `--image-scope global` l'inclut.
- Un élément peut avoir `images` sans `locales` (images seulement).
- **Les images sont comparées par leurs pixels décodés, pas par les octets du fichier.** Le tableau de bord ré-encode les PNG téléversés : le fichier stocké n'a jamais les mêmes octets que le vôtre, mais les pixels sont identiques. Edictora télécharge chaque image du tableau de bord (l'original `=s0`, en HTTPS uniquement depuis `*.googleusercontent.com`, sans cookie) et compare les empreintes des pixels dans l'ordre. Si une image ne peut pas être téléchargée ou décodée, le résultat est « comparaison impossible » : jamais « identique » ni « remplacer ».
- `push --yes` remplace un emplacement entier (tout supprimer, puis téléverser dans l'ordre) uniquement s'il diffère, enregistre un brouillon, recharge et vérifie à nouveau. Ordre : icône de la boutique, petite tuile, marquee, captures globales, puis les captures localisées de chaque langue.
- **La suppression d'une image prend effet immédiatement sur le tableau de bord** (il demande « cette action est irréversible » et, après rechargement sans enregistrer, l'emplacement restait vide). Si un push s'arrête en cours de route, le brouillon peut rester privé de certaines images : relancez-le pour terminer. Edictora ne touche jamais un élément en attente d'examen.
- Un élément à une seule langue n'a pas de captures localisées ; utilisez `--image-scope global`. Si une langue de `localizedScreenshots` n'est pas sur le tableau de bord, Edictora s'arrête avant de rien modifier : utilisez `--image-scope global` ou `--locale`.
- Si Edictora ne peut pas confirmer que le changement de langue a modifié le contenu de la page (par exemple, si la description et les captures localisées sont les mêmes que dans la langue précédente), il s'arrête sans rien écrire (code de sortie 4). S'il ne peut pas confirmer le changement en relisant la page après l'enregistrement, les modifications enregistrées restent enregistrées, mais il se termine par une erreur (code de sortie 1) au lieu de signaler un succès.
- L'écriture d'images ne fonctionne que lorsque le tableau de bord est en japonais (les libellés anglais ne sont pas vérifiés).

```powershell
edictora diff --only images --item <id>                                  # Images only (read-only)
edictora push --only images --image-scope global --item <id> --yes      # Replace global images, save as draft, verify
```

#### Onglet Confidentialité (facultatif)

Lorsque vous ajoutez une permission à une extension, l'onglet **Confidentialité** du tableau de bord (Privacy practices) exige une justification avant que l'élément puisse être soumis à l'examen. Ajoutez `privacy` à un élément pour lire, comparer et enregistrer ces champs comme brouillon depuis vos fichiers sources. Comme pour les autres champs, **les clés que vous n'écrivez pas ne sont jamais touchées**.

```jsonc
"privacy": {
  // Text fields use the same "file + sectionStart / sectionEnd" as `description`
  "singlePurpose": { "file": "webstore/store-listing.txt", "sectionStart": "^■ Single purpose$", "sectionEnd": "^■ Data usage$" },
  "permissions": {                                  // manifest permission name -> justification; host permissions use the special key "host"
    "activeTab": { "file": "webstore/store-listing.txt", "sectionStart": "^  activeTab:$", "sectionEnd": "^  scripting:$" },
    "host": { "file": "webstore/store-listing.txt", "sectionStart": "^  Host permissions:$", "sectionEnd": "^■ Privacy policy URL$" }
  },
  "dataUsage": {
    "collected": ["personallyIdentifiable", "authentication"],   // the kinds to check; the rest are unchecked
    "certify": true                                            // checks the three declarations; only true is allowed
  },
  "policyUrl": "https://example.com/privacy"            // absolute http(s) URL; "" means the field should be empty
}
```

- Le texte est extrait du fichier comme `description` (voir plus haut). Les lignes vides initiales sont retirées, ainsi que l'indentation commune ; les justifications indentées sous `  activeTab:` fonctionnent donc telles quelles. Aucun texte ne peut être vide et chacun doit tenir dans 1 000 caractères ; Edictora le vérifie avant d'ouvrir Chrome (code de sortie 2).
- `collected` accepte `personallyIdentifiable`, `health`, `financial`, `authentication`, `personalCommunications`, `location`, `webHistory`, `userActivity` et `websiteContent` (seuls ceux indiqués sont cochés, les autres sont décochés). `certify` ne peut valoir que `true` (il coche les trois déclarations, comme « je ne vends pas… ») ; `false` ou l'omettre est une erreur de configuration.
- **L'ensemble des permissions est aussi vérifié.** Si vous écrivez `permissions`, une permission présente dans la configuration mais absente du tableau de bord (ou l'inverse) apparaît dans le résultat et `push` s'arrête avant d'écrire quoi que ce soit : ajoutez-la à la configuration ou corrigez le manifest.
- `policyUrl` est le champ de l'URL de la politique de confidentialité : une URL http(s) absolue (2 048 caractères au maximum) ou `""` pour indiquer que le champ doit être vide. Une clé omise n'est jamais modifiée. Elle est enregistrée avec les autres champs de cet onglet.
- `remoteCode` (`{ "uses": false }` ou `{ "uses": true, "justification": {...} }`) est accepté dans la configuration, mais la section correspondante du tableau de bord n'a pas encore pu être vérifiée sur un écran réel ; si vous l'écrivez, `diff` signale une erreur et `push` s'arrête. Ne l'écrivez pas pour l'instant.
- Ne fonctionne que lorsque le tableau de bord est en japonais (les libellés anglais ne sont pas vérifiés). Enregistré uniquement comme brouillon ; Edictora ne soumet jamais à l'examen.
- Un élément peut avoir `privacy` sans `locales` ni `images` (onglet Confidentialité seulement).

```powershell
edictora diff --only privacy --item <id>          # Privacy practices tab only (read-only)
edictora push --only privacy --item <id> --yes    # Rewrite differing fields, save as draft, reload and verify
```

### 2. Se connecter

```powershell
edictora login
```

Chrome s'ouvre avec le profil dédié. Connectez-vous-y à Google et ouvrez le tableau de bord développeur.
- Dès qu'Edictora voit le tableau de bord, il conserve la connexion dans le profil et se ferme.
- Il attend jusqu'à 10 minutes par défaut. Utilisez `--wait <minutes>` pour définir une durée de 1 à 120 minutes.
- Edictora ne manipule jamais votre mot de passe ni vos codes de vérification ; vous les saisissez vous-même.

#### Créer un nouvel article (`create`)

```powershell
edictora create --package build\extension.zip --yes
```

- Envoie un paquet Manifest V3 (ZIP), crée un article en brouillon et affiche le nouvel ID et les étapes suivantes (ajouter `itemId` à `items[]` → `push` → `submit`). Le fichier de configuration n’est pas modifié. `--item`, `--locale` et `--only` ne sont pas acceptés.
- **Un brouillon ne peut être ni supprimé ni annulé.** Si un article du même nom existe ou si la limite est atteinte, rien n’est créé et le code de sortie est 4.
- Le code 6 signifie qu’après l’envoi du fichier, la création ne peut pas être confirmée. **Ne relancez pas `create`** ; vérifiez la liste dans le tableau de bord et, si le brouillon y figure, ajoutez son ID à `items[]`.
- Fonctionne uniquement avec le tableau de bord en japonais. Indisponible via MCP.

### 3. Comparer et mettre à jour

```powershell
edictora diff                                   # Show differences for all items (read-only)
edictora pull --item <id>                       # Show current values (read-only)
edictora push --item <id> --locale en           # Show differences and stop (no --yes, so nothing is written)
edictora push --item <id> --locale en --yes     # Rewrite differing fields, save as draft, verify
edictora submit --item <id> --yes               # Submit one item for review
```

| Code de sortie | Signification |
|---|---|
| 0 | Succès (aucune différence) |
| 1 | Erreur d'exécution (échec d'une opération sur le tableau de bord, vérification non concordante, même profil Chrome utilisé par un autre edictora, etc.) |
| 2 | Arguments ou configuration non valides, ou variables d'environnement `CWS_*` de `api` / `AMO_JWT_*` de `amo` absentes ou non valides (Chrome n'est pas ouvert) |
| 3 | Différences détectées (`diff`, ou `push` sans `--yes`) |
| 4 | Écriture interrompue (examen en attente, ou état impossible à déterminer ; avec `amo`, pas une extension activée au statut public, en attente d'examen ou incomplet : vérifiez avec `amo diff` ; avec `amo create`, le GUID existe déjà ; avec `create`, un article du même nom existe ou la limite est atteinte) |
| 5 | Connexion requise (l'attente automatique de connexion n'a pas abouti, ou la session a expiré en cours de travail ; en relançant la commande, une fenêtre de connexion s'ouvre si nécessaire) |
| 6 | Résultat inconnu ou appliqué en partie seulement (écritures de `api` et `amo`, et `create` ; vérifiez avec `api status` / `amo diff` / la liste du tableau de bord avant de réessayer) |
| 130 | Interrompu (Ctrl+C) |

La progression est envoyée sur la sortie d'erreur standard et les résultats sur la sortie standard.

`pull`, `diff`, `push` et `submit` exécutent Chrome sans fenêtre (headless), de sorte que Chrome ne vienne jamais se placer devant votre travail.
Pour observer ce qui se passe, ajoutez `--show-browser`. `login` affiche toujours une fenêtre, car vous la manipulez à la main. Si votre connexion Google a expiré, `pull`, `diff`, `push` et `submit` ouvrent eux-mêmes une fenêtre Chrome, attendent que vous vous connectiez (10 minutes au maximum), la ferment, puis poursuivent. Ils s'arrêtent avec le code de sortie 5 si cette connexion n'aboutit pas (délai dépassé, fenêtre fermée, ou Chrome sans fenêtre du même profil qui empêche de l'afficher), ou si la session expire en cours de travail (aucune fenêtre ne s'ouvre alors ; relancez la commande).

> [!WARNING]
> `--show-browser` est destiné aux personnes qui regardent l'écran. Ne l'utilisez pas lorsque vous exécutez Edictora depuis un agent IA ou un script : une fenêtre Chrome apparaîtrait sur l'écran de l'utilisateur, et l'IA ne peut de toute façon pas la voir.
> Pour trouver la cause d'un échec, utilisez le message d'erreur et l'instantané texte de la page enregistré lors de l'échec.
> - Le message d'erreur indique l'élément qui recouvre, les limites de l'élément et la taille de la fenêtre d'affichage.
> - Les instantanés de la page (fichiers texte listant, ligne par ligne, le rôle, le nom, la valeur, l'état et la position de chaque élément visible) sont enregistrés dans `%LOCALAPPDATA%\Edictora.Data\diagnostics`, et le message d'erreur indique le chemin. Un instantané est aussi enregistré lorsque `pull` ou `diff` ne parvient pas à lire le tableau de bord. Edictora ne fait aucune capture d'écran.

#### API du Chrome Web Store (`api`)

L'envoi, la publication, l'état et les statistiques passent par `api`, qui appelle directement l'API du Chrome Web Store (v2) sans ouvrir Chrome ni utiliser `config.json`.

```powershell
edictora api status --item <id>                                       # consulter l'état (lecture seule)
edictora api upload-and-publish --item <id> --zip ext.zip --yes       # envoyer un ZIP et le soumettre à examen
edictora api rollback --item <id> --new-version 1.2.4 --reason "..." --validate-only   # validation seule (sans --yes)
```

| action | Description |
|---|---|
| `status` / `reviews` / `rating-summary` / `metrics` | Consulte l'état, les avis, le résumé des notes et les statistiques (lecture seule) |
| `upload` | Envoie un ZIP comme brouillon (`--zip` ; `--yes` requis) |
| `publish` | Soumet le brouillon à examen (`--staged` `--deploy-percentage` `--skip-review` `--block-on-warnings` ; `--yes` requis) |
| `upload-and-publish` | Envoie puis, seulement si la fin de l'envoi est confirmée, soumet à examen (`--yes` requis) |
| `cancel-submission` | Annule une soumission en attente d'examen (`--yes` requis) |
| `deploy-percentage` | Augmente le pourcentage de déploiement (`--percent` ; `--yes` requis) |
| `rollback` | Republie une ancienne version comme nouvelle version, sans examen, pour tous les utilisateurs (`--new-version` `--reason` ; `--yes` requis, sauf avec `--validate-only`. Validez d'abord) |

- L'authentification utilise les variables d'environnement `CWS_CLIENT_ID`, `CWS_CLIENT_SECRET`, `CWS_REFRESH_TOKEN` (refresh token OAuth ; les comptes de service ne sont pas pris en charge) et `CWS_PUBLISHER_ID`. Si l'une manque ou n'est pas valide, la commande s'arrête avec le code de sortie 2 avant toute requête et n'affiche que les noms des variables. Les destinations de connexion ne peuvent pas être modifiées. `CWS_PUBLISHER_ID` doit être votre publisherId réel (pas `me` ; 8 caractères au minimum).
- Le JSON de CWS est écrit sur la sortie standard, les résumés et conseils sur la sortie d'erreur. Les valeurs secrètes n'apparaissent ni dans la sortie ni dans les journaux.
- Le code de sortie 6 signifie qu'après l'envoi d'une écriture, le résultat est inconnu ou n'a peut-être été appliqué qu'en partie (également quand l'envoi du ZIP est encore en cours de traitement ou impossible à confirmer, et quand la publication échoue après l'envoi). Avant de renvoyer le fichier ou de réessayer, vérifiez avec `edictora api status --item <id>`.
- Cela n'a pas encore été vérifié avec la véritable API du Chrome Web Store.

### 4. L'utiliser depuis des agents IA (MCP)

`edictora mcp` est un serveur MCP qui fonctionne via l'entrée et la sortie standard. Une fois enregistré auprès de Claude Code, de Codex ou d'un autre client, l'IA peut trouver et utiliser Edictora lorsqu'elle modifie vos fiches du Chrome Web Store.

**Setup enregistre automatiquement Edictora auprès de Claude Code et de Codex**, si leurs CLI officielles (`claude` et `codex`) sont dans le `PATH`. Seuls `claude.exe` et `codex.exe` sont recherchés, pas les wrappers `.cmd` (installés par npm, par exemple) ; si vous n'avez qu'un `.cmd`, enregistrez Edictora manuellement en suivant les étapes ci-dessous. La désinstallation supprime uniquement les enregistrements qui pointent vers Edictora.
- Si une CLI était absente au moment de l'installation, ou si l'enregistrement n'a pas abouti à temps, Edictora réessaie à votre prochaine ouverture de session. Il en va de même si vous installez une CLI plus tard.
- Si vous supprimez vous-même un enregistrement après son ajout, Edictora ne le rajoute pas.

Pour la version Portable, ou pour les clients autres que ces deux-là (comme Claude Desktop ou une passerelle), enregistrez-le une fois avec l'une des méthodes ci-dessous.
Indiquez l'exe installé par un chemin absolu :
- Version Setup : `%LOCALAPPDATA%\Edictora\current\edictora.exe`. Ce chemin reste le même lorsque les mises à jour automatiques remplacent les fichiers.
- Version Portable : `current\edictora.exe` dans le dossier où vous l'avez extraite.

`edictora` dans le `PATH` fonctionne aussi, mais les clients lancés avant l'installation ne voient pas le nouveau `PATH` ; un chemin absolu est donc plus sûr.

**Claude Code** (pour tous les projets)

```powershell
claude mcp add --scope user edictora -- "$env:LOCALAPPDATA\Edictora\current\edictora.exe" mcp
```

**Codex**

```powershell
codex mcp add edictora -- "$env:LOCALAPPDATA\Edictora\current\edictora.exe" mcp
```

Ou ajoutez-le à `%USERPROFILE%\.codex\config.toml` (remplacez `<username>`) :

```toml
[mcp_servers.edictora]
command = 'C:\Users\<username>\AppData\Local\Edictora\current\edictora.exe'
args = ["mcp"]
```

**Claude Desktop et les autres clients configurés avec un fichier JSON** (remplacez `<username>`) :

```json
{
  "mcpServers": {
    "edictora": {
      "command": "C:\\Users\\<username>\\AppData\\Local\\Edictora\\current\\edictora.exe",
      "args": ["mcp"]
    }
  }
}
```

Si vous utilisez une passerelle MCP (comme Toolport), enregistrez la même commande (stdio, argument `mcp`) sur la passerelle. Les outils qui ouvrent Chrome prennent plusieurs minutes : augmentez le délai d'attente par appel de la passerelle (pour Toolport, définissez `requestTimeoutMs` sur le serveur `edictora` dans `registry.json`, par exemple `1800000`). Avec une limite de 30 secondes, `edictora_diff` et `edictora_push` sont interrompus en cours de route.

**Toolport et enregistrement automatique (version Setup)**
- La vérification s'effectue sur n'importe quel système (Windows, macOS et Linux) ; Setup lui-même n'est actuellement distribué que pour Windows.
- Pour Claude Code et Codex séparément, Setup omet `claude mcp add` / `codex mcp add` lorsque les deux conditions suivantes sont remplies : (1) les paramètres de ce client contiennent la passerelle Toolport (`mcpServers` dans `~/.claude.json`, ou `~/.codex/config.toml`), et (2) le registry de Toolport (`%APPDATA%\Toolport\registry.json` ; l'emplacement peut être modifié avec `TOOLPORT_REGISTRY` / `TOOLPORT_DATA_DIR`) contient un serveur activé qui lance un `edictora.exe` avec l'argument `mcp`, dans un profil utilisé. S'il s'agit du même fichier que celui enregistré par Setup (comparé comme le même fichier), le motif noté est `toolport` ; s'il s'agit d'un autre fichier, c'est `toolport-foreign` ; dans les deux cas, Setup omet l'enregistrement direct. Si cela ne peut pas être déterminé, Edictora enregistre directement comme auparavant. Edictora fait cette vérification sous Windows, macOS et Linux (emplacement par défaut du registry : Windows `%APPDATA%\Toolport\registry.json`, macOS `~/Library/Application Support/Toolport/registry.json`, Linux `$XDG_CONFIG_HOME/Toolport/registry.json` s'il s'agit d'un chemin absolu, sinon `~/.config/Toolport/registry.json`) ; sur tout autre système, il ne la fait pas et enregistre directement.
- Un enregistrement déjà présent n'est jamais supprimé. Si vous retirez plus tard la passerelle Toolport de ce client, ou si l'exécutable vers lequel pointe Toolport n'existe plus, Edictora ajoute l'enregistrement direct à la prochaine mise à jour ou à la prochaine ouverture de session (l'exécutable de mise à jour lancé à l'ouverture de session). Si vous désactivez ou supprimez Edictora dans Toolport, Edictora ne l'ajoute pas. Un client que Setup a déjà enregistré directement une fois n'est pas rajouté automatiquement, même si vous retirez l'enregistrement vous-même ; seul un client que Setup avait omis est rajouté.
- Si vous ajoutez Toolport plus tard et souhaitez ne supprimer que l'enregistrement direct, exécutez `claude mcp remove edictora --scope user` ou `codex mcp remove edictora`.
- Si Toolport fournit un autre `edictora.exe` (et non celui enregistré par Setup), Setup omet aussi l'enregistrement direct, note le motif `toolport-foreign` et écrit un avertissement dans `%LOCALAPPDATA%\Edictora.Data\logs\Edictora_yyyy-MM-dd.log`. Pour corriger, faites pointer le `command` du serveur `edictora` de Toolport vers l'exécutable de la version Setup (`%LOCALAPPDATA%\Edictora\current\edictora.exe`). Ne copiez pas l'exécutable ailleurs ; une copie n'est pas mise à jour. La vérification est refaite à chaque Setup, mise à jour et ouverture de session : lorsque Toolport pointe vers l'exécutable de Setup, l'enregistrement passe à `toolport`, et si l'exécutable visé par Toolport disparaît, Edictora enregistre directement.
- La quarantaine des outils de Toolport (les outils sont mis en quarantaine lorsqu'une mise à jour les modifie) n'est pas vérifiée.
- Vous pouvez choisir le comportement avec `mcpRegistration` dans `%APPDATA%\Edictora\config.json` : `auto` (par défaut ; le comportement ci-dessus), `direct` (toujours enregistrer directement) ou `off` (ne jamais enregistrer ni réparer automatiquement ; la désinstallation retire toujours les enregistrements qui pointent vers Edictora). Le programme d'installation ne lit que le chemin de configuration par défaut, pas une configuration indiquée avec `--config`. Les autres commandes signalent toute autre valeur comme une erreur de configuration. Le programme d'installation traite une valeur non valide, ou un fichier de configuration qui n'est pas du JSON valide, comme `auto` et la consigne dans le journal.

| Outil | Ce qu'il fait |
|---|---|
| `edictora_list_items` | Affiche ce que couvre le fichier de configuration (éléments, locales, fichiers sources). N'ouvre pas de navigateur. |
| `edictora_diff` | Affiche les différences avec les fichiers sources (lecture seule) |
| `edictora_pull` | Affiche les valeurs actuelles (lecture seule) |
| `edictora_push` | Réécrit les champs qui diffèrent et les enregistre en brouillon. Sans `confirm: true`, il affiche les différences et s'arrête (simulation). |
| `edictora_submit` | Envoie un élément pour examen. `item` et `confirm: true` sont obligatoires. |
| `edictora_amo_*` (3) | Fiches des modules Firefox (AMO) : `edictora_amo_pull`, `edictora_amo_diff` (lecture seule) et `edictora_amo_push` (exige `item` et `confirm: true`). `AMO_JWT_ISSUER` / `AMO_JWT_SECRET` se définissent dans l'env du serveur MCP |
| `edictora_api_*` (10) | API du Chrome Web Store : `status` `upload` `publish` `upload_and_publish` `cancel_submission` `deploy_percentage` `rollback` `reviews` `rating_summary` `metrics`. Les 6 outils d'écriture exigent `confirm: true` (`rollback` non, avec `validateOnly: true`). |

- Il y a 18 outils au total (fiches 5, `edictora_amo_*` 3, `edictora_api_*` 10).
- Les outils d'API lisent les variables `CWS_*` dans l'env du serveur MCP. L'enregistrement direct effectué par Setup dans Claude Code et Codex ne définit pas cet env : avec cet enregistrement, les outils d'API se terminent avec le code de sortie 2. Ajoutez `CWS_*` à l'env de l'entrée d'enregistrement (dans Toolport par exemple).

- Les outils exécutent le même code que la CLI, avec les mêmes protections et les mêmes codes de sortie. Chaque résultat commence par le code de sortie et sa signification. Des différences détectées (3) ne sont pas traitées comme une erreur.
- Les clients ne peuvent pas choisir d'afficher le navigateur (`--show-browser`), exécuter `login`, ni définir le profil ou chrome.exe. Chrome s'exécute toujours sans fenêtre, sauf la fenêtre de connexion décrite ci-dessous.
- Si votre connexion a expiré, Edictora ouvre sur votre écran une fenêtre Chrome pour vous connecter, attend que vous ayez terminé (10 minutes au maximum), puis poursuit l'appel de l'outil. Si elle n'aboutit pas, l'outil vous demande d'exécuter `edictora login` dans un terminal.
- Les appels s'exécutent un par un, dans l'ordre. Vous pouvez annuler un appel en cours avec `notifications/cancelled`.
- Un `diff` portant sur tous les éléments peut prendre plusieurs minutes ; prévoyez donc un délai d'expiration généreux dans votre client.

## Modules Firefox (AMO)

`edictora amo pull|diff|push [--item <addon>]... [--locale <code>]... [--config <fichier>]` gère les fiches des modules Firefox sur addons.mozilla.org via l'API v5 d'AMO. Il n'utilise ni Chrome, ni profil dédié, ni connexion. La configuration se trouve dans `amoAddons[]` du même `config.json` (indépendant de `items[]` ; les champs omis ne sont jamais touchés et une chaîne vide est une erreur).

```jsonc
{
  "amoAddons": [{
    "addon": "my-addon",              // slug, GUID ou identifiant numérique
    "baseDir": "D:\\Dev\\MyExtension",
    "locales": { "en-US": {
      "name": "My Addon", "summary": "Does one thing well.",
      "description": { "file": "store/en.md", "sectionStart": "^# Description", "sectionEnd": "^# " },
      "homepage": "https://example.com/", "supportUrl": "https://example.com/support",
      "supportEmail": "support@example.com", "privacyPolicy": { "file": "PRIVACY.md" }
    }},
    "categories": ["bookmarks"], "tags": ["notes"],
    "screenshots": [{ "file": "shots/1.png", "caption": { "en-US": "Main view" } }],
    "icon": "icons/icon-128.png"
  }]
}
```

- `name` et `summary` acceptent une chaîne ou le même objet `file` / `sectionStart` / `sectionEnd` que `description`. `description` et `privacyPolicy` sont traités comme du texte brut : les symboles Markdown sont échappés pour s'afficher tels quels, et les URL qu'AMO transforme en liens restent considérées comme identiques.
- L'authentification utilise les variables d'environnement `AMO_JWT_ISSUER` et `AMO_JWT_SECRET` (votre clé d'API AMO). Le point de terminaison ne peut pas être changé. Si elles manquent ou sont invalides, l'exécution s'arrête avec le code 2 avant toute requête. Un JWT est créé par requête et n'est jamais envoyé lors du téléchargement des images.
- `pull` et `diff` affichent seulement. `diff` renvoie 3 s'il y a des différences et 1 si un champ n'est pas comparable (par exemple une icône servie dans une autre taille).
- `push` exige exactement un `--item` et `--yes`, lit et compare toujours d'abord, et n'écrit que dans les extensions non désactivées au statut public, en attente d'examen ou incomplet (sinon code 4). Ordre : champs, politique de confidentialité, captures d'écran (créer, réordonner, supprimer le reste), icône ; puis relecture pour vérifier. **AMO peut publier ces écritures immédiatement, sans examen.**
- Le code 6 (résultat inconnu ou appliqué en partie) signifie qu'il faut lancer `edictora amo diff` avant de réessayer. Les écritures ne sont jamais réessayées automatiquement.
- `amo create --item <guid> --package <fichier> --license <slug> [--source <archive>] --yes` crée un nouveau module référencé (listed) (cela soumet sa première version à l'examen), puis écrit la fiche comme `push`. L'entrée de configuration dont `addon` est ce GUID doit avoir `categories`, ainsi que `name` et `summary` dans la langue qu'AMO utilisera par défaut (le `default_locale` de `manifest.json`, ou `en-US` s'il n'y en a pas ou si AMO ne propose pas cette langue) ; le `manifest.json` du paquet doit déclarer le même `browser_specific_settings.gecko.id`. `--source` (`.zip`, `.tar.gz`, `.tgz`, `.tar.bz2`) joint le code source, qu'AMO exige pour du code empaqueté ou minifié. Un GUID existant arrête avec le code 4 ; après le code 6, vérifiez d'abord avec `edictora amo pull`.
- Pas encore vérifié avec l'API AMO réelle (par exemple suppression des aperçus, hôtes d'images, réduction de l'icône et l'ensemble d'`amo create`).

## Protections

- Par défaut, Edictora se contente d'afficher les différences et ne change rien. Il n'écrit qu'avec `push --yes` et n'envoie pour examen qu'avec `submit --item <id> --yes`.
- L'enregistrement d'un brouillon et l'envoi pour examen sont deux opérations distinctes. L'envoi se fait un élément à la fois ; il n'y a pas d'envoi groupé.
- Avant d'enregistrer, Edictora vérifie que chaque champ réécrit correspond exactement au fichier source. Après l'enregistrement, il recharge la page et vérifie de nouveau. Si quoi que ce soit ne correspond pas, il n'enregistre pas, ou il s'arrête avec une erreur.
- Pour chaque locale, Edictora change de langue, réécrit les champs, les vérifie, enregistre, puis recharge et vérifie de nouveau. Si une locale échoue, le reste de cet élément est ignoré.
  - Il n'y a pas de retour en arrière entre les locales : les locales enregistrées avant l'échec restent enregistrées en brouillon.
  - Rien n'est publié tant que vous n'envoyez pas l'élément pour examen.
- Edictora n'écrit pas lorsque le statut de l'élément ne peut pas être confirmé comme sûr pour la modification, par exemple « Examen en attente ». Il n'annule jamais un examen.
- Les champs et les boutons sont trouvés par leur libellé, leur rôle et leur texte, jamais par des noms de classes CSS. Si une recherche ne correspond pas à exactement un élément, Edictora s'arrête.
- Chrome est démarré sans indicateurs d'automatisation et fermé proprement. **Le profil n'est jamais supprimé.**
- Un seul edictora (CLI ou outil MCP) utilise un profil Chrome à la fois. Si un autre edictora l'utilise déjà, la commande lancée en second se termine avec le code 1 sans ouvrir Chrome. Juste avant d'enregistrer, de supprimer ou d'importer des images, ou de soumettre pour examen, Edictora vérifie à nouveau que l'onglet est toujours sur la page de l'élément.
- Les instantanés texte de la page pris en cas d'échec sont enregistrés dans `%LOCALAPPDATA%\Edictora.Data\diagnostics`, jamais dans votre dépôt. Ils peuvent contenir les valeurs des champs de la page du tableau de bord (le publisherId ainsi que le nom et l'adresse e-mail de votre compte Google sont masqués).
- Les mises à jour d'images ne remplacent que les emplacements qui diffèrent. Elles ne touchent pas à l'ordre des images, et ne peuvent jamais soumettre à l'examen (le code des images n'a aucun moyen de l'appeler).
- Les mises à jour de l'onglet Confidentialité ne modifient que les champs qui diffèrent, ne soumettent jamais à l'examen (le code n'a aucun moyen de l'appeler) et s'arrêtent sans rien écrire si les permissions du tableau de bord ne correspondent pas à la configuration.

- Les écritures de `api` (envoi, publication, annulation, pourcentage de déploiement, rollback) ne s'exécutent qu'avec `--yes` (en MCP, `confirm: true`) ; `rollback --validate-only` ne fait que valider et n'en a pas besoin. « Il n'annule jamais un examen », plus haut, concerne l'écriture de la fiche par `push` ; une soumission en attente n'est annulée que par un `api cancel-submission --yes` explicite.
- Si le résultat d'une écriture de `api` est inconnu, la commande s'arrête avec le code de sortie 6 et ne réessaie pas automatiquement. Ne renvoyez rien avant d'avoir vérifié avec `api status`.

## Où les fichiers sont stockés

| Contenu | Emplacement |
|---|---|
| Fichier de configuration (association des fichiers sources) | `%APPDATA%\Edictora\config.json` |
| Profil Chrome (contient votre connexion) | `%LOCALAPPDATA%\Edictora.Data\chrome-profile` |
| Journaux (y compris les résultats des mises à jour) | `%LOCALAPPDATA%\Edictora.Data\logs` |
| Instantanés texte de la page en cas d'échec | `%LOCALAPPDATA%\Edictora.Data\diagnostics` |
| L'application elle-même (installée avec Setup) | `%LOCALAPPDATA%\Edictora` (entièrement supprimée à la désinstallation) |

Les données sont conservées dans `Edictora.Data`, séparément de l'application, afin que la désinstallation ne supprime pas aussi votre profil Chrome connecté. Les données situées dans d'anciens emplacements (comme `%LOCALAPPDATA%\Edictora\chrome-profile`) ne sont pas migrées automatiquement.

Le profil Chrome contient vos cookies de connexion. Ne le partagez pas et supprimez-le vous-même lorsque vous n'en avez plus besoin.
L'ID de l'éditeur (une partie de l'URL du tableau de bord) est masqué dans les journaux.

### Si la configuration semble absente (application de bureau Claude)

L'application de bureau Claude est une application empaquetée (MSIX). Lorsqu'un programme lancé depuis celle-ci crée un **nouveau** dossier sous `%APPDATA%` ou `%LOCALAPPDATA%`, Windows le place dans le stockage privé de l'application (`%LOCALAPPDATA%\Packages\<paquet>\LocalCache\...`) au lieu de l'emplacement réel, et un terminal normal ne peut pas le voir. Edictora avertit sur la sortie d'erreur lorsqu'il lit la configuration ou le profil Chrome depuis un tel endroit et, si la configuration est absente, liste les copies trouvées à cet endroit. Pour corriger, déplacez le fichier (ou le dossier) vers l'emplacement réel indiqué dans le message, par exemple `%APPDATA%\Edictora\config.json`. Edictora ne lit ni ne déplace jamais ces copies de lui-même.

## Compilation

Le programme principal est écrit en Rust (`crates/edictora/`).

```powershell
cargo build --release          # target\release\edictora.exe and edictora-updater.exe (Bun not needed)
cargo test
cargo fmt --check
cargo clippy --all-targets -- -D warnings
```

Les scripts qui s'exécutent dans les pages du tableau de bord se trouvent dans `page-scripts/` (Bun + TypeScript). Le fichier généré `page-scripts/dist/edictora.js` est intégré à l'exe ; vous n'avez donc besoin de Bun que si vous modifiez ces scripts.

```powershell
cd page-scripts
bun install --frozen-lockfile   # install dependencies (TypeScript only)
bun run typecheck      # type-check
bun run build          # regenerate dist/edictora.js
bun run check          # check that dist/edictora.js is up to date
bun test               # run the page-script tests (fake DOM)
```

**Expressions régulières dans `sectionStart` / `sectionEnd`** : Edictora utilise la crate `regex` de Rust ; les assertions avant (lookahead), arrière (lookbehind) (`(?=…)`, `(?!…)`, `(?<=…)`, `(?<!…)`) et les références arrière (`\1`) ne sont donc pas prises en charge ; elles provoquent une erreur au chargement de la configuration. Les motifs ordinaires comme `^■ Description` fonctionnent tels quels.

Pour les tests, vous pouvez remplacer :
- La racine des données locales avec `EDICTORA_LOCAL_ROOT` (par défaut `%LOCALAPPDATA%\Edictora.Data`)
- La racine itinérante avec `EDICTORA_ROAMING_ROOT` (par défaut `%APPDATA%\Edictora`)
- La source des mises à jour avec `EDICTORA_UPDATE_URL` (par défaut `https://edictora.kagayoi.com` ; le `http://` simple n'est autorisé que pour `127.0.0.1`)

Le paquet Velopack contient à la fois `edictora.exe` (l'exe principal) et `edictora-updater.exe`.
- Les mises à jour n'utilisent pas la crate velopack : Edictora récupère lui-même le flux, télécharge et vérifie les paquets avec WinHTTP, l'API HTTP intégrée à Windows.
- L'installation, le remplacement des fichiers et la désinstallation sont confiés à Setup.exe et Update.exe de Velopack.

## Distribution

Les versions sont servies depuis Cloudflare R2 à l'adresse `https://edictora.kagayoi.com` (canal Velopack `win`). Consultez [docs/release.md](docs/release.md) pour le processus de publication.

## Licence

Consultez [LICENSE](LICENSE). Pour la confidentialité, consultez [PRIVACY_POLICY.md](PRIVACY_POLICY.md).
