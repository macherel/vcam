// The web UI in English, French and German.
//
// index.html is written in English. Its fixed texts (markup) are translated when the page loads,
// by looking each text up in these tables; the texts built by the script go through tr() and
// trn(). The tables are keyed by the English text; {name} marks a value filled in at run time.
// A text with a singular and a plural is keyed by its English plural and has both forms.
"use strict";

const LANGUAGES = { en: "English", fr: "Français", de: "Deutsch" };

const TRANSLATIONS = {
  fr: {
    // Page
    "vcam": "vcam",
    "connecting…": "connexion…",
    "API docs": "Doc de l'API",
    "Preview": "Aperçu",
    "When off, this page doesn't keep the camera on": "Désactivé, cette page ne garde pas la caméra allumée",
    "Live preview": "Aperçu en direct",
    "Live output of the virtual camera": "Sortie en direct de la caméra virtuelle",
    "Waiting for frames…": "En attente d'images…",
    "Drop to use as the background": "Déposer pour en faire l'arrière-plan",
    "This is what video apps receive from the virtual camera. Drop an image or a video on it to use it as the background.":
      "C'est ce que les applications vidéo reçoivent de la caméra virtuelle. Déposez-y une image ou une vidéo pour en faire l'arrière-plan.",
    "This is what video apps receive from the virtual camera ({device}). Drop an image or a video on it to use it as the background.":
      "C'est ce que les applications vidéo reçoivent de la caméra virtuelle ({device}). Déposez-y une image ou une vidéo pour en faire l'arrière-plan.",
    "Effects": "Effets",
    "Settings you rarely change: the cat's options, the face detector's debug view":
      "Réglages peu utilisés : options des stickers, vue de débogage du détecteur de visages",
    "Advanced": "Avancé",
    "Language": "Langue",
    "Automatic ({name})": "Automatique ({name})",

    // Stickers
    "Stickers": "Stickers",
    "Manage the images: tags, switch them on or off, add or delete your own":
      "Gérer les images : tags, activer ou désactiver, ajouter ou supprimer les vôtres",
    "Manage the images": "Gérer les images",
    "Off": "Off",
    "On": "On",
    "Add a sticker": "Ajouter un sticker",
    "Images placed in the background, behind you. \"+\" adds one. In the preview, drag a sticker to move it and its corner to resize it; its gear sets it up (one image, or random images among some tags) and its × removes it. A random sticker shows another image each time the camera turns on.":
      "Des images placées dans l'arrière-plan, derrière vous. « + » en ajoute une. Dans l'aperçu, faites glisser un sticker pour le déplacer et son coin pour le redimensionner ; sa roue crantée le configure (une image, ou des images au hasard parmi certains tags) et sa × le supprime. Un sticker aléatoire montre une autre image à chaque allumage de la caméra.",
    "Add your own images with the gear beside \"Stickers\" (shown with \"Advanced\"), or put image files in {folder} (SVG, PNG, JPEG, WebP or GIF).":
      "Ajoutez vos propres images avec la roue crantée à côté de « Stickers » (visible avec « Avancé »), ou copiez des fichiers image dans {folder} (SVG, PNG, JPEG, WebP ou GIF).",
    "A random sticker needs at least one tag": "Un sticker aléatoire a besoin d'au moins un tag",
    "Sticker": "Sticker",
    "Sticker {n}": "Sticker {n}",
    "What the sticker shows": "Ce que montre le sticker",
    "One image": "Une image",
    "Random image": "Image aléatoire",
    "Picked among the images tagged": "Tirée parmi les images avec le tag",
    "Tags the images are picked among": "Tags parmi lesquels les images sont tirées",
    "The images it picks from: choose one to show it now": "Les images parmi lesquelles il tire : choisissez-en une pour l'afficher tout de suite",
    "Show only the images tagged": "N'afficher que les images avec le tag",
    "The images switched on have no tags: add some with the gear beside \"Stickers\".":
      "Les images activées n'ont pas de tag : ajoutez-en avec la roue crantée à côté de « Stickers ».",
    "(showing now)": "(affichée en ce moment)",
    ": click to show it now": " : cliquer pour l'afficher tout de suite",
    "{n} images to pick from; another one each time the camera turns on.": [
      "{n} image à tirer ; une autre à chaque allumage de la caméra.",
      "{n} images à tirer ; une autre à chaque allumage de la caméra.",
    ],
    "Choose at least one tag.": "Choisissez au moins un tag.",
    "Showing now: {name} (choose another above to show it now).": "Affichée en ce moment : {name} (choisissez-en une autre ci-dessus pour l'afficher).",
    "Image": "Image",
    "All": "Toutes",
    "All the images": "Toutes les images",
    "No image with these tags.": "Aucune image avec ces tags.",
    "Beckoning paw": "Patte qui salue",
    "Play the animation": "Jouer l'animation",
    "Unticked: only the first frame is shown": "Décoché : seule la première image est affichée",
    "Only the built-in cats and SVGs with a paw rig can beckon": "Seuls les chats inclus et les SVG avec une patte articulée peuvent saluer",
    "Size": "Taille",
    "{n}% of the height": "{n} % de la hauteur",
    "Remove this sticker": "Supprimer ce sticker",
    "Set up this sticker": "Configurer ce sticker",
    "random": "aléatoire",
    "{what}: drag to move, drag the corner to resize, or use the arrow keys (Shift+arrows to resize); Enter sets it up, Delete removes it":
      "{what} : faire glisser pour déplacer, glisser le coin pour redimensionner, ou utiliser les flèches (Maj+flèches pour redimensionner) ; Entrée le configure, Suppr le supprime",
    "Set up {what}": "Configurer {what}",
    "Remove {what}": "Supprimer {what}",
    "Close": "Fermer",
    "Sticker images": "Images des stickers",
    "Tags group the images for random stickers. Images switched off are hidden from the menu and never picked at random. Drag an image by its ⋮⋮ handle to move it (or press the arrow keys on the handle).":
      "Les tags regroupent les images pour les stickers aléatoires. Les images désactivées sont masquées du menu et jamais tirées au sort. Faites glisser une image par sa poignée ⋮⋮ pour la déplacer (ou utilisez les flèches sur la poignée).",
    "Existing tags are suggested below: Down arrow to reach them.": "Les tags existants sont suggérés en dessous : flèche bas pour les atteindre.",
    "Switch them all on": "Tout activer",
    "Your own images need a settings folder (vcam was started without one)": "Vos propres images ont besoin d'un dossier de réglages (vcam a été lancé sans)",
    "Please choose SVG, PNG, JPEG, WebP or GIF images": "Choisissez des images SVG, PNG, JPEG, WebP ou GIF",
    "Added {name}": "{name} ajoutée",
    "(shown by a sticker)": "(affichée par un sticker)",
    "{name} switched on": "{name} activée",
    "Tags of {name}": "Tags de {name}",
    "Remove the tag \"{tag}\"": "Retirer le tag « {tag} »",
    "Remove the tag {tag} from {name}": "Retirer le tag {tag} de {name}",
    "+ tag": "+ tag",
    "Add a tag to {name}": "Ajouter un tag à {name}",
    "Drag to move it, or use the arrow keys": "Faire glisser pour la déplacer, ou utiliser les flèches",
    "Move {name}: left and right arrows, Home or End": "Déplacer {name} : flèches gauche et droite, Début ou Fin",
    "Delete {name}": "Supprimer {name}",
    "Add your own images (SVG, PNG, JPEG, WebP or GIF), or drop them here": "Ajouter vos propres images (SVG, PNG, JPEG, WebP ou GIF), ou les déposer ici",
    "Add images…": "Ajouter des images…",
    "Your images are kept in {folder}: you can also copy files there.": "Vos images sont gardées dans {folder} : vous pouvez aussi y copier des fichiers.",
    "Delete \"{name}\"? The file {file} is removed from {folder}.": "Supprimer « {name} » ? Le fichier {file} est retiré de {folder}.",
    "Deleted {name}": "{name} supprimée",
    "Existing tags to add to {name}": "Tags existants à ajouter à {name}",
    "Add the tag \"{tag}\"": "Ajouter le tag « {tag} »",
    "{name}: your image ({file})": "{name} : votre image ({file})",
    "{name}: your animation ({file})": "{name} : votre animation ({file})",
    "Your image {file}": "Votre image {file}",
    "Your animation {file}": "Votre animation {file}",
    // The built-in cats
    "Classic": "Classique",
    "Kuro": "Kuro",
    "Kin": "Kin",
    "Sakura": "Sakura",
    "Chibi": "Chibi",
    "Neon": "Néon",
    "Pixel": "Pixel",
    "Ukiyo-e": "Ukiyo-e",
    "Cyber": "Cyber",
    "Spooky": "Effrayant",
    "Watercolor": "Aquarelle",
    "Steampunk": "Steampunk",
    "white calico": "calico blanc",
    "black cat, gold lines": "chat noir, traits dorés",
    "all gold": "tout en or",
    "pink, cherry blossom": "rose, fleurs de cerisier",
    "round, big eyes": "rond, grands yeux",
    "glowing outlines": "contours lumineux",
    "8-bit pixel art": "pixel art 8 bits",
    "vintage woodblock print": "estampe ancienne",
    "chrome cyborg, visor": "cyborg chromé, visière",
    "stitched, striped, big eyes": "cousu, rayé, grands yeux",
    "soft paint washes": "lavis de peinture doux",
    "goggles, brass gears": "lunettes, engrenages en laiton",

    // Face decorations
    "Face decoration": "Décoration du visage",
    "Pick one or several: drawn on every face in the picture, following it as you move and tilt your head.":
      "Choisissez-en une ou plusieurs : dessinées sur chaque visage de l'image, elles le suivent quand vous bougez et penchez la tête.",
    "Show what the face detector finds (debug)": "Montrer ce que trouve le détecteur de visages (débogage)",
    "Box: white · eyes:": "Cadre : blanc · yeux :",
    "right": "droit",
    "left": "gauche",
    "nose": "nez",
    "mouth": "bouche",
    "· ears:": "· oreilles :",
    ". The person's right and left: their right eye is on the left of the picture.":
      ". Droite et gauche de la personne : son œil droit est à gauche de l'image.",
    "Unavailable: face detection needs ONNX Runtime and models/blaze_face_short_range.onnx.":
      "Indisponible : la détection de visages a besoin d'ONNX Runtime et de models/blaze_face_short_range.onnx.",
    "No face found: face the camera, in good light.": "Aucun visage trouvé : placez-vous face à la caméra, avec un bon éclairage.",
    "{n} faces found · detection {ms} ms per frame": [
      "{n} visage trouvé · détection {ms} ms par image",
      "{n} visages trouvés · détection {ms} ms par image",
    ],
    "Cat ears": "Oreilles de chat",
    "Party hat": "Chapeau de fête",
    "Crown": "Couronne",
    "Santa hat": "Bonnet de père Noël",
    "Sunglasses": "Lunettes de soleil",
    "Santa beard": "Barbe de père Noël",
    "Mustache": "Moustache",

    // Status
    "Status": "État",
    "frames / s": "images / s",
    "compositing ms": "ms de composition",
    "segmentation ms": "ms de segmentation",
    "Camera": "Caméra",
    "In use": "Utilisation",
    "Format": "Format",
    "Output": "Sortie",
    "Model": "Modèle",
    "Uptime": "En marche depuis",
    "Version": "Version",
    "disconnected": "déconnecté",
    "vcam (disconnected)": "vcam (déconnecté)",
    "always on (the virtual camera doesn't report its viewers)": "toujours allumée (la caméra virtuelle ne signale pas qui la regarde)",
    "on: {n} apps using the virtual camera": [
      "allumée : {n} application utilise la caméra virtuelle",
      "allumée : {n} applications utilisent la caméra virtuelle",
    ],
    "always on (set to never turn off)": "toujours allumée (réglée pour ne jamais s'éteindre)",
    "on for this preview (no app is using the virtual camera)": "allumée pour cet aperçu (aucune application n'utilise la caméra virtuelle)",
    "off: no app is using the virtual camera": "éteinte : aucune application n'utilise la caméra virtuelle",
    "(asked {size})": "(demandé {size})",
    "Debug mode (--dump): frames go to a file, not to a virtual camera.": "Mode débogage (--dump) : les images vont dans un fichier, pas vers une caméra virtuelle.",
    "none (passthrough only)": "aucun (sans traitement seulement)",

    // Background
    "Background": "Arrière-plan",
    "Settings you rarely change: blur strength, links, the model…": "Réglages peu utilisés : intensité du flou, liens, modèle…",
    "Mode": "Mode",
    "Blur": "Flou",
    "Blur strength": "Intensité du flou",
    "Background image": "Image d'arrière-plan",
    "Current background": "Arrière-plan actuel",
    "Choose or drop a file": "Choisir ou déposer un fichier",
    "Replace the background": "Remplacer l'arrière-plan",
    "Image, animated GIF or video · fills the frame": "Image, GIF animé ou vidéo · remplit le cadre",
    "Image or animated GIF · fills the frame (videos need ffmpeg)": "Image ou GIF animé · remplit le cadre (les vidéos ont besoin de ffmpeg)",
    "Current: still image": "Actuel : image fixe",
    "Current: animation (plays in a loop)": "Actuel : animation (en boucle)",
    "Current: video (plays in a loop)": "Actuel : vidéo (en boucle)",
    "Current: image from a link, updated {every}": "Actuel : image d'un lien, mise à jour {every}",
    "Remove the background image": "Retirer l'image d'arrière-plan",
    "Upload a background image first": "Envoyez d'abord une image d'arrière-plan",
    "…or paste a link or a file path": "…ou collez un lien ou le chemin d'un fichier",
    "Background image link or file path": "Lien ou chemin de fichier de l'image d'arrière-plan",
    "Download the link": "Télécharger le lien",
    "Download once": "Télécharger une fois",
    "Update every minute": "Mettre à jour chaque minute",
    "Update every 5 min": "Mettre à jour toutes les 5 min",
    "Update every 10 min": "Mettre à jour toutes les 10 min",
    "Update every 15 min": "Mettre à jour toutes les 15 min",
    "Update every 30 min": "Mettre à jour toutes les 30 min",
    "Update every hour": "Mettre à jour toutes les heures",
    "Update every day": "Mettre à jour tous les jours",
    "Update {every}": "Mettre à jour {every}",
    "every minute": "chaque minute",
    "every hour": "toutes les heures",
    "every day": "tous les jours",
    "every {n} hours": "toutes les {n} heures",
    "every {n} min": "toutes les {n} min",
    "{n} d": "{n} j",
    "{n} h": "{n} h",
    "{n} min": "{n} min",
    "Keep this link as a favorite": "Garder ce lien en favori",
    "Use": "Utiliser",
    "Favorites": "Favoris",
    "Favorites ({n})": "Favoris ({n})",
    "New folder": "Nouveau dossier",
    "Show": "Afficher",
    "at once": "à la fois",
    "Favorite links": "Liens favoris",
    "A link can be a web address (http://, https://), a file:// link or the full path of a file on this computer, such as ~/Pictures/beach.jpg: keep it with ☆ to find it in the favorites.":
      "Un lien peut être une adresse web (http://, https://), un lien file:// ou le chemin complet d'un fichier sur cet ordinateur, comme ~/Images/plage.jpg : gardez-le avec ☆ pour le retrouver dans les favoris.",
    "Links can contain the date and time: {YYYY} {MM} {DD} {hh} {mm}, with minutes rounded down to the update interval. If the newest image isn't online yet, the previous one is shown.":
      "Les liens peuvent contenir la date et l'heure : {YYYY} {MM} {DD} {hh} {mm}, les minutes étant arrondies à l'intervalle de mise à jour. Si l'image la plus récente n'est pas encore en ligne, la précédente est affichée.",
    "Last update failed: {error}": "La dernière mise à jour a échoué : {error}",
    "Showing the image of {when}. Checks for a new one {every}.": "Image de {when} affichée. Vérifie s'il y en a une nouvelle {every}.",
    "Downloading the newest image…": "Téléchargement de l'image la plus récente…",
    "Please choose an image (JPEG, PNG, WebP, GIF) or a video": "Choisissez une image (JPEG, PNG, WebP, GIF) ou une vidéo",
    "Video backgrounds need ffmpeg, which is not installed on this computer": "Les arrière-plans vidéo ont besoin de ffmpeg, qui n'est pas installé sur cet ordinateur",
    "That file is larger than 300 MB": "Ce fichier dépasse 300 Mo",
    "Uploading and checking the video…": "Envoi et vérification de la vidéo…",
    "Uploading…": "Envoi…",
    "Downloading…": "Téléchargement…",
    "Reading…": "Lecture…",
    "an http://, https:// or file:// link, or the full path of a file": "un lien http://, https:// ou file://, ou le chemin complet d'un fichier",
    "Please use {kinds}": "Utilisez {kinds}",
    "Type or paste {kinds} first": "Tapez ou collez d'abord {kinds}",
    "Please drop an image, or {kinds}": "Déposez une image, ou {kinds}",
    "This file wasn't found in your folders: paste its path instead (e.g. ~/Pictures/beach.jpg)":
      "Ce fichier n'a pas été trouvé dans vos dossiers : collez plutôt son chemin (par ex. ~/Images/plage.jpg)",
    "Name of the new folder:": "Nom du nouveau dossier :",
    "Name of the folder:": "Nom du dossier :",
    "Name of this favorite:": "Nom de ce favori :",
    "Drag to move": "Faire glisser pour déplacer",
    "Close the folder": "Fermer le dossier",
    "Open the folder": "Ouvrir le dossier",
    "Updated {every}": "Mis à jour {every}",
    "updated {every}": "mis à jour {every}",
    "Rename \"{name}\"": "Renommer « {name} »",
    "Delete the folder \"{name}\"": "Supprimer le dossier « {name} »",
    "Remove \"{name}\" from the favorites": "Retirer « {name} » des favoris",
    "Delete the folder \"{name}\" and the {n} favorites in it?": [
      "Supprimer le dossier « {name} » et le favori qu'il contient ?",
      "Supprimer le dossier « {name} » et les {n} favoris qu'il contient ?",
    ],
    "Favorite renamed": "Favori renommé",
    "Added to the favorites": "Ajouté aux favoris",
    "RVM": "RVM",
    "MediaPipe": "MediaPipe",
    "Not installed": "Non installé",
    "loading {model}…": "chargement de {model}…",
    "RVM: best edges, more CPU. MediaPipe: fast, coarser edges.": "RVM : meilleurs contours, plus de CPU. MediaPipe : rapide, contours plus grossiers.",
    "Matte resolution": "Résolution du masque",
    "Higher: sharper hair edges, more CPU. Can't exceed the output resolution.":
      "Plus haute : cheveux plus nets, plus de CPU. Ne peut pas dépasser la résolution de sortie.",
    "Higher than the output resolution": "Plus haute que la résolution de sortie",
    "Mask smoothing": "Lissage du masque",
    "Steadier edges vs. less lag when moving (MediaPipe only).": "Contours plus stables ou moins de retard en bougeant (MediaPipe seulement).",
    "Changes are saved to {file} and restored at the next start.": "Les changements sont enregistrés dans {file} et restaurés au prochain démarrage.",
    "Changes are not saved (vcam was started with --no-save).": "Les changements ne sont pas enregistrés (vcam a été lancé avec --no-save).",

    // Devices
    "Devices": "Périphériques",
    "Settings you rarely change: format, frame rate, resolutions, idle delay…": "Réglages peu utilisés : format, fréquence d'images, résolutions, délai d'inactivité…",
    "Frame rate": "Fréquence d'images",
    "Camera resolution": "Résolution de la caméra",
    "Scaled to the output resolution; safe to change during a call.": "Mise à l'échelle de la résolution de sortie ; peut être changée pendant un appel.",
    "Steady frame rate in low light": "Fréquence d'images stable en faible lumière",
    "In the dark, the camera keeps its full frame rate (picture a bit darker) instead of slowing down to brighten it.":
      "Dans le noir, la caméra garde toute sa fréquence d'images (image un peu plus sombre) au lieu de ralentir pour l'éclaircir.",
    "This camera doesn't offer this setting.": "Cette caméra ne propose pas ce réglage.",
    "Turn the camera off": "Éteindre la caméra",
    "After the last app stops using the virtual camera. A short delay avoids turning the camera off and on when an app briefly restarts its stream.":
      "Après que la dernière application a cessé d'utiliser la caméra virtuelle. Un court délai évite d'éteindre et de rallumer la caméra quand une application relance brièvement son flux.",
    "Never (keep it on)": "Jamais (la garder allumée)",
    "Right away": "Tout de suite",
    "After {n} seconds": ["Après {n} seconde", "Après {n} secondes"],
    "After {n} minutes": ["Après {n} minute", "Après {n} minutes"],
    "Virtual camera": "Caméra virtuelle",
    "Output resolution": "Résolution de sortie",
    "What video apps receive. May be refused while an app is using the camera.":
      "Ce que reçoivent les applications vidéo. Peut être refusée pendant qu'une application utilise la caméra.",
    "Apply": "Appliquer",
    "Applying…": "Application…",
    "Cancel": "Annuler",
    "Rescan devices": "Rechercher les périphériques",
    "Devices updated": "Périphériques mis à jour",
    "(virtual)": "(virtuelle)",
    "(not found)": "(introuvable)",
    "(not offered)": "(non proposé)",
    "Auto": "Auto",
    "Auto ({format})": "Auto ({format})",
    "up to {n} fps": "jusqu'à {n} i/s",

    // Preview, help, features
    "vcam is not reachable": "vcam est injoignable",
    "Preview off: this page doesn't use the camera.": "Aperçu désactivé : cette page n'utilise pas la caméra.",
    "Help: {what}": "Aide : {what}",
    "Features": "Fonctionnalités",
    "Features switched off are hidden and have no effect. Their settings are kept.":
      "Les fonctionnalités désactivées sont masquées et sans effet. Leurs réglages sont conservés.",
    "Restore the defaults": "Rétablir les valeurs par défaut",
    "on by default": "activée par défaut",
    "off by default": "désactivée par défaut",
    "Background blur": "Flou d'arrière-plan",
    "The Blur mode.": "Le mode Flou.",
    "The Image mode: an image, animation or video behind you.": "Le mode Image : une image, une animation ou une vidéo derrière vous.",
    "Backgrounds from a link": "Arrière-plans depuis un lien",
    "Downloaded once or updated at regular intervals, and favorite links. Needs the background image.":
      "Téléchargés une fois ou mis à jour à intervalles réguliers, et liens favoris. Nécessite l'image d'arrière-plan.",
    "Images in the background: the maneki-nekos and your own.": "Des images dans l'arrière-plan : les maneki-nekos et les vôtres.",
    "Face decorations": "Décorations du visage",
    "Sunglasses, hats, a beard… following each face.": "Lunettes de soleil, chapeaux, barbe… qui suivent chaque visage.",
    "Face decoration debug": "Débogage des décorations du visage",
    "Shows what the face detector finds. Needs the face decorations.": "Montre ce que trouve le détecteur de visages. Nécessite les décorations du visage.",
    "Model choice": "Choix du modèle",
    "Choosing between RVM and MediaPipe. Switched off, the model in use is kept.": "Choisir entre RVM et MediaPipe. Désactivé, le modèle en cours est conservé.",
    "Title bar": "Barre de titre",
    "The bar at the top of this page, with the API docs link.": "La barre en haut de cette page, avec le lien vers la doc de l'API.",
    "The Status panel: frame rate, timings, devices and model in use.": "Le panneau État : fréquence d'images, durées, périphériques et modèle utilisés.",
  },

  de: {
    // Page
    "vcam": "vcam",
    "connecting…": "verbinde…",
    "API docs": "API-Doku",
    "Preview": "Vorschau",
    "When off, this page doesn't keep the camera on": "Aus: Diese Seite hält die Kamera nicht an",
    "Live preview": "Live-Vorschau",
    "Live output of the virtual camera": "Live-Ausgabe der virtuellen Kamera",
    "Waiting for frames…": "Warte auf Bilder…",
    "Drop to use as the background": "Ablegen, um es als Hintergrund zu verwenden",
    "This is what video apps receive from the virtual camera. Drop an image or a video on it to use it as the background.":
      "Das empfangen Video-Apps von der virtuellen Kamera. Legen Sie ein Bild oder ein Video darauf ab, um es als Hintergrund zu verwenden.",
    "This is what video apps receive from the virtual camera ({device}). Drop an image or a video on it to use it as the background.":
      "Das empfangen Video-Apps von der virtuellen Kamera ({device}). Legen Sie ein Bild oder ein Video darauf ab, um es als Hintergrund zu verwenden.",
    "Effects": "Effekte",
    "Settings you rarely change: the cat's options, the face detector's debug view":
      "Selten geänderte Einstellungen: Sticker-Optionen, Debug-Ansicht der Gesichtserkennung",
    "Advanced": "Erweitert",
    "Language": "Sprache",
    "Automatic ({name})": "Automatisch ({name})",

    // Stickers
    "Stickers": "Sticker",
    "Manage the images: tags, switch them on or off, add or delete your own":
      "Bilder verwalten: Tags, ein- oder ausschalten, eigene hinzufügen oder löschen",
    "Manage the images": "Bilder verwalten",
    "Off": "Aus",
    "On": "An",
    "Add a sticker": "Sticker hinzufügen",
    "Images placed in the background, behind you. \"+\" adds one. In the preview, drag a sticker to move it and its corner to resize it; its gear sets it up (one image, or random images among some tags) and its × removes it. A random sticker shows another image each time the camera turns on.":
      "Bilder im Hintergrund, hinter Ihnen. „+“ fügt eines hinzu. Ziehen Sie in der Vorschau einen Sticker, um ihn zu verschieben, und seine Ecke, um die Größe zu ändern; sein Zahnrad richtet ihn ein (ein Bild oder zufällige Bilder aus einigen Tags), sein × entfernt ihn. Ein zufälliger Sticker zeigt bei jedem Einschalten der Kamera ein anderes Bild.",
    "Add your own images with the gear beside \"Stickers\" (shown with \"Advanced\"), or put image files in {folder} (SVG, PNG, JPEG, WebP or GIF).":
      "Fügen Sie eigene Bilder mit dem Zahnrad neben „Sticker“ hinzu (sichtbar mit „Erweitert“) oder legen Sie Bilddateien in {folder} ab (SVG, PNG, JPEG, WebP oder GIF).",
    "A random sticker needs at least one tag": "Ein zufälliger Sticker braucht mindestens einen Tag",
    "Sticker": "Sticker",
    "Sticker {n}": "Sticker {n}",
    "What the sticker shows": "Was der Sticker zeigt",
    "One image": "Ein Bild",
    "Random image": "Zufälliges Bild",
    "Picked among the images tagged": "Ausgewählt aus den Bildern mit dem Tag",
    "Tags the images are picked among": "Tags, aus denen die Bilder ausgewählt werden",
    "The images it picks from: choose one to show it now": "Die Bilder, aus denen er wählt: eines auswählen, um es sofort zu zeigen",
    "Show only the images tagged": "Nur die Bilder mit dem Tag zeigen",
    "The images switched on have no tags: add some with the gear beside \"Stickers\".":
      "Die eingeschalteten Bilder haben keine Tags: Fügen Sie welche mit dem Zahnrad neben „Sticker“ hinzu.",
    "(showing now)": "(wird gerade gezeigt)",
    ": click to show it now": ": klicken, um es sofort zu zeigen",
    "{n} images to pick from; another one each time the camera turns on.": [
      "{n} Bild zur Auswahl; bei jedem Einschalten der Kamera ein anderes.",
      "{n} Bilder zur Auswahl; bei jedem Einschalten der Kamera ein anderes.",
    ],
    "Choose at least one tag.": "Wählen Sie mindestens einen Tag.",
    "Showing now: {name} (choose another above to show it now).": "Gerade gezeigt: {name} (oben ein anderes wählen, um es sofort zu zeigen).",
    "Image": "Bild",
    "All": "Alle",
    "All the images": "Alle Bilder",
    "No image with these tags.": "Kein Bild mit diesen Tags.",
    "Beckoning paw": "Winkende Pfote",
    "Play the animation": "Animation abspielen",
    "Unticked: only the first frame is shown": "Nicht angehakt: Nur das erste Einzelbild wird gezeigt",
    "Only the built-in cats and SVGs with a paw rig can beckon": "Nur die mitgelieferten Katzen und SVGs mit beweglicher Pfote können winken",
    "Size": "Größe",
    "{n}% of the height": "{n} % der Höhe",
    "Remove this sticker": "Diesen Sticker entfernen",
    "Set up this sticker": "Diesen Sticker einrichten",
    "random": "zufällig",
    "{what}: drag to move, drag the corner to resize, or use the arrow keys (Shift+arrows to resize); Enter sets it up, Delete removes it":
      "{what}: ziehen zum Verschieben, Ecke ziehen zum Ändern der Größe, oder Pfeiltasten (Umschalt+Pfeile für die Größe); Eingabe richtet ihn ein, Entf entfernt ihn",
    "Set up {what}": "{what} einrichten",
    "Remove {what}": "{what} entfernen",
    "Close": "Schließen",
    "Sticker images": "Sticker-Bilder",
    "Tags group the images for random stickers. Images switched off are hidden from the menu and never picked at random. Drag an image by its ⋮⋮ handle to move it (or press the arrow keys on the handle).":
      "Tags gruppieren die Bilder für zufällige Sticker. Ausgeschaltete Bilder sind im Menü ausgeblendet und werden nie zufällig gewählt. Ziehen Sie ein Bild an seinem Griff ⋮⋮, um es zu verschieben (oder drücken Sie die Pfeiltasten auf dem Griff).",
    "Existing tags are suggested below: Down arrow to reach them.": "Vorhandene Tags werden unten vorgeschlagen: Pfeil nach unten, um sie zu erreichen.",
    "Switch them all on": "Alle einschalten",
    "Your own images need a settings folder (vcam was started without one)": "Eigene Bilder brauchen einen Einstellungsordner (vcam wurde ohne gestartet)",
    "Please choose SVG, PNG, JPEG, WebP or GIF images": "Bitte SVG-, PNG-, JPEG-, WebP- oder GIF-Bilder wählen",
    "Added {name}": "{name} hinzugefügt",
    "(shown by a sticker)": "(von einem Sticker gezeigt)",
    "{name} switched on": "{name} eingeschaltet",
    "Tags of {name}": "Tags von {name}",
    "Remove the tag \"{tag}\"": "Tag „{tag}“ entfernen",
    "Remove the tag {tag} from {name}": "Tag {tag} von {name} entfernen",
    "+ tag": "+ Tag",
    "Add a tag to {name}": "Tag zu {name} hinzufügen",
    "Drag to move it, or use the arrow keys": "Ziehen zum Verschieben, oder Pfeiltasten verwenden",
    "Move {name}: left and right arrows, Home or End": "{name} verschieben: Pfeile links und rechts, Pos1 oder Ende",
    "Delete {name}": "{name} löschen",
    "Add your own images (SVG, PNG, JPEG, WebP or GIF), or drop them here": "Eigene Bilder hinzufügen (SVG, PNG, JPEG, WebP oder GIF) oder hier ablegen",
    "Add images…": "Bilder hinzufügen…",
    "Your images are kept in {folder}: you can also copy files there.": "Ihre Bilder liegen in {folder}: Sie können auch Dateien dorthin kopieren.",
    "Delete \"{name}\"? The file {file} is removed from {folder}.": "„{name}“ löschen? Die Datei {file} wird aus {folder} entfernt.",
    "Deleted {name}": "{name} gelöscht",
    "Existing tags to add to {name}": "Vorhandene Tags für {name}",
    "Add the tag \"{tag}\"": "Tag „{tag}“ hinzufügen",
    "{name}: your image ({file})": "{name}: Ihr Bild ({file})",
    "{name}: your animation ({file})": "{name}: Ihre Animation ({file})",
    "Your image {file}": "Ihr Bild {file}",
    "Your animation {file}": "Ihre Animation {file}",
    // The built-in cats
    "Classic": "Klassisch",
    "Kuro": "Kuro",
    "Kin": "Kin",
    "Sakura": "Sakura",
    "Chibi": "Chibi",
    "Neon": "Neon",
    "Pixel": "Pixel",
    "Ukiyo-e": "Ukiyo-e",
    "Cyber": "Cyber",
    "Spooky": "Gruselig",
    "Watercolor": "Aquarell",
    "Steampunk": "Steampunk",
    "white calico": "weiß, dreifarbig",
    "black cat, gold lines": "schwarze Katze, goldene Linien",
    "all gold": "ganz in Gold",
    "pink, cherry blossom": "rosa, Kirschblüten",
    "round, big eyes": "rund, große Augen",
    "glowing outlines": "leuchtende Umrisse",
    "8-bit pixel art": "8-Bit-Pixelkunst",
    "vintage woodblock print": "alter Holzschnitt",
    "chrome cyborg, visor": "Chrom-Cyborg, Visier",
    "stitched, striped, big eyes": "genäht, gestreift, große Augen",
    "soft paint washes": "weiche Lasuren",
    "goggles, brass gears": "Schutzbrille, Messingzahnräder",

    // Face decorations
    "Face decoration": "Gesichtsdekoration",
    "Pick one or several: drawn on every face in the picture, following it as you move and tilt your head.":
      "Eine oder mehrere wählen: Sie werden auf jedes Gesicht im Bild gezeichnet und folgen ihm, wenn Sie sich bewegen und den Kopf neigen.",
    "Show what the face detector finds (debug)": "Zeigen, was die Gesichtserkennung findet (Debug)",
    "Box: white · eyes:": "Rahmen: weiß · Augen:",
    "right": "rechts",
    "left": "links",
    "nose": "Nase",
    "mouth": "Mund",
    "· ears:": "· Ohren:",
    ". The person's right and left: their right eye is on the left of the picture.":
      ". Rechts und links der Person: Ihr rechtes Auge ist links im Bild.",
    "Unavailable: face detection needs ONNX Runtime and models/blaze_face_short_range.onnx.":
      "Nicht verfügbar: Die Gesichtserkennung braucht ONNX Runtime und models/blaze_face_short_range.onnx.",
    "No face found: face the camera, in good light.": "Kein Gesicht gefunden: Schauen Sie bei gutem Licht in die Kamera.",
    "{n} faces found · detection {ms} ms per frame": [
      "{n} Gesicht gefunden · Erkennung {ms} ms pro Bild",
      "{n} Gesichter gefunden · Erkennung {ms} ms pro Bild",
    ],
    "Cat ears": "Katzenohren",
    "Party hat": "Partyhut",
    "Crown": "Krone",
    "Santa hat": "Weihnachtsmütze",
    "Sunglasses": "Sonnenbrille",
    "Santa beard": "Weihnachtsmannbart",
    "Mustache": "Schnurrbart",

    // Status
    "Status": "Status",
    "frames / s": "Bilder / s",
    "compositing ms": "ms Komposition",
    "segmentation ms": "ms Segmentierung",
    "Camera": "Kamera",
    "In use": "In Gebrauch",
    "Format": "Format",
    "Output": "Ausgabe",
    "Model": "Modell",
    "Uptime": "Laufzeit",
    "Version": "Version",
    "disconnected": "getrennt",
    "vcam (disconnected)": "vcam (getrennt)",
    "always on (the virtual camera doesn't report its viewers)": "immer an (die virtuelle Kamera meldet ihre Zuschauer nicht)",
    "on: {n} apps using the virtual camera": [
      "an: {n} App nutzt die virtuelle Kamera",
      "an: {n} Apps nutzen die virtuelle Kamera",
    ],
    "always on (set to never turn off)": "immer an (so eingestellt, dass sie nie ausgeht)",
    "on for this preview (no app is using the virtual camera)": "an für diese Vorschau (keine App nutzt die virtuelle Kamera)",
    "off: no app is using the virtual camera": "aus: keine App nutzt die virtuelle Kamera",
    "(asked {size})": "(angefordert {size})",
    "Debug mode (--dump): frames go to a file, not to a virtual camera.": "Debug-Modus (--dump): Die Bilder gehen in eine Datei, nicht an eine virtuelle Kamera.",
    "none (passthrough only)": "keines (nur Durchleitung)",

    // Background
    "Background": "Hintergrund",
    "Settings you rarely change: blur strength, links, the model…": "Selten geänderte Einstellungen: Unschärfe, Links, Modell…",
    "Mode": "Modus",
    "Blur": "Unschärfe",
    "Blur strength": "Stärke der Unschärfe",
    "Background image": "Hintergrundbild",
    "Current background": "Aktueller Hintergrund",
    "Choose or drop a file": "Datei wählen oder ablegen",
    "Replace the background": "Hintergrund ersetzen",
    "Image, animated GIF or video · fills the frame": "Bild, animiertes GIF oder Video · füllt das Bild",
    "Image or animated GIF · fills the frame (videos need ffmpeg)": "Bild oder animiertes GIF · füllt das Bild (Videos brauchen ffmpeg)",
    "Current: still image": "Aktuell: Standbild",
    "Current: animation (plays in a loop)": "Aktuell: Animation (in Schleife)",
    "Current: video (plays in a loop)": "Aktuell: Video (in Schleife)",
    "Current: image from a link, updated {every}": "Aktuell: Bild von einem Link, aktualisiert {every}",
    "Remove the background image": "Hintergrundbild entfernen",
    "Upload a background image first": "Laden Sie zuerst ein Hintergrundbild hoch",
    "…or paste a link or a file path": "…oder einen Link oder Dateipfad einfügen",
    "Background image link or file path": "Link oder Dateipfad des Hintergrundbilds",
    "Download the link": "Link herunterladen",
    "Download once": "Einmal herunterladen",
    "Update every minute": "Jede Minute aktualisieren",
    "Update every 5 min": "Alle 5 Min. aktualisieren",
    "Update every 10 min": "Alle 10 Min. aktualisieren",
    "Update every 15 min": "Alle 15 Min. aktualisieren",
    "Update every 30 min": "Alle 30 Min. aktualisieren",
    "Update every hour": "Stündlich aktualisieren",
    "Update every day": "Täglich aktualisieren",
    "Update {every}": "Aktualisieren: {every}",
    "every minute": "jede Minute",
    "every hour": "stündlich",
    "every day": "täglich",
    "every {n} hours": "alle {n} Stunden",
    "every {n} min": "alle {n} Min.",
    "{n} d": "{n} T",
    "{n} h": "{n} Std.",
    "{n} min": "{n} Min.",
    "Keep this link as a favorite": "Diesen Link als Favorit behalten",
    "Use": "Verwenden",
    "Favorites": "Favoriten",
    "Favorites ({n})": "Favoriten ({n})",
    "New folder": "Neuer Ordner",
    "Show": "Zeige",
    "at once": "auf einmal",
    "Favorite links": "Favorisierte Links",
    "A link can be a web address (http://, https://), a file:// link or the full path of a file on this computer, such as ~/Pictures/beach.jpg: keep it with ☆ to find it in the favorites.":
      "Ein Link kann eine Webadresse (http://, https://), ein file://-Link oder der vollständige Pfad einer Datei auf diesem Computer sein, etwa ~/Bilder/strand.jpg: Behalten Sie ihn mit ☆, um ihn in den Favoriten wiederzufinden.",
    "Links can contain the date and time: {YYYY} {MM} {DD} {hh} {mm}, with minutes rounded down to the update interval. If the newest image isn't online yet, the previous one is shown.":
      "Links können Datum und Uhrzeit enthalten: {YYYY} {MM} {DD} {hh} {mm}, die Minuten auf das Aktualisierungsintervall abgerundet. Ist das neueste Bild noch nicht online, wird das vorherige gezeigt.",
    "Last update failed: {error}": "Letzte Aktualisierung fehlgeschlagen: {error}",
    "Showing the image of {when}. Checks for a new one {every}.": "Zeigt das Bild von {when}. Sucht {every} nach einem neuen.",
    "Downloading the newest image…": "Lade das neueste Bild herunter…",
    "Please choose an image (JPEG, PNG, WebP, GIF) or a video": "Bitte ein Bild (JPEG, PNG, WebP, GIF) oder ein Video wählen",
    "Video backgrounds need ffmpeg, which is not installed on this computer": "Video-Hintergründe brauchen ffmpeg, das auf diesem Computer nicht installiert ist",
    "That file is larger than 300 MB": "Diese Datei ist größer als 300 MB",
    "Uploading and checking the video…": "Lade das Video hoch und prüfe es…",
    "Uploading…": "Lade hoch…",
    "Downloading…": "Lade herunter…",
    "Reading…": "Lese…",
    "an http://, https:// or file:// link, or the full path of a file": "einen http://-, https://- oder file://-Link oder den vollständigen Pfad einer Datei",
    "Please use {kinds}": "Bitte verwenden Sie {kinds}",
    "Type or paste {kinds} first": "Geben Sie zuerst {kinds} ein",
    "Please drop an image, or {kinds}": "Bitte ein Bild ablegen, oder {kinds}",
    "This file wasn't found in your folders: paste its path instead (e.g. ~/Pictures/beach.jpg)":
      "Diese Datei wurde in Ihren Ordnern nicht gefunden: Fügen Sie stattdessen ihren Pfad ein (z. B. ~/Bilder/strand.jpg)",
    "Name of the new folder:": "Name des neuen Ordners:",
    "Name of the folder:": "Name des Ordners:",
    "Name of this favorite:": "Name dieses Favoriten:",
    "Drag to move": "Ziehen zum Verschieben",
    "Close the folder": "Ordner schließen",
    "Open the folder": "Ordner öffnen",
    "Updated {every}": "Aktualisiert {every}",
    "updated {every}": "aktualisiert {every}",
    "Rename \"{name}\"": "„{name}“ umbenennen",
    "Delete the folder \"{name}\"": "Ordner „{name}“ löschen",
    "Remove \"{name}\" from the favorites": "„{name}“ aus den Favoriten entfernen",
    "Delete the folder \"{name}\" and the {n} favorites in it?": [
      "Ordner „{name}“ und den darin enthaltenen Favoriten löschen?",
      "Ordner „{name}“ und die {n} darin enthaltenen Favoriten löschen?",
    ],
    "Favorite renamed": "Favorit umbenannt",
    "Added to the favorites": "Zu den Favoriten hinzugefügt",
    "RVM": "RVM",
    "MediaPipe": "MediaPipe",
    "Not installed": "Nicht installiert",
    "loading {model}…": "lade {model}…",
    "RVM: best edges, more CPU. MediaPipe: fast, coarser edges.": "RVM: beste Kanten, mehr CPU. MediaPipe: schnell, gröbere Kanten.",
    "Matte resolution": "Maskenauflösung",
    "Higher: sharper hair edges, more CPU. Can't exceed the output resolution.":
      "Höher: schärfere Haarkanten, mehr CPU. Kann die Ausgabeauflösung nicht überschreiten.",
    "Higher than the output resolution": "Höher als die Ausgabeauflösung",
    "Mask smoothing": "Maskenglättung",
    "Steadier edges vs. less lag when moving (MediaPipe only).": "Ruhigere Kanten oder weniger Verzögerung bei Bewegung (nur MediaPipe).",
    "Changes are saved to {file} and restored at the next start.": "Änderungen werden in {file} gespeichert und beim nächsten Start wiederhergestellt.",
    "Changes are not saved (vcam was started with --no-save).": "Änderungen werden nicht gespeichert (vcam wurde mit --no-save gestartet).",

    // Devices
    "Devices": "Geräte",
    "Settings you rarely change: format, frame rate, resolutions, idle delay…": "Selten geänderte Einstellungen: Format, Bildrate, Auflösungen, Leerlaufzeit…",
    "Frame rate": "Bildrate",
    "Camera resolution": "Kameraauflösung",
    "Scaled to the output resolution; safe to change during a call.": "Wird auf die Ausgabeauflösung skaliert; kann während eines Anrufs geändert werden.",
    "Steady frame rate in low light": "Stabile Bildrate bei wenig Licht",
    "In the dark, the camera keeps its full frame rate (picture a bit darker) instead of slowing down to brighten it.":
      "Im Dunkeln behält die Kamera ihre volle Bildrate (Bild etwas dunkler), statt langsamer zu werden, um es aufzuhellen.",
    "This camera doesn't offer this setting.": "Diese Kamera bietet diese Einstellung nicht.",
    "Turn the camera off": "Kamera ausschalten",
    "After the last app stops using the virtual camera. A short delay avoids turning the camera off and on when an app briefly restarts its stream.":
      "Nachdem die letzte App die virtuelle Kamera nicht mehr nutzt. Eine kurze Verzögerung verhindert, dass die Kamera aus- und wieder angeht, wenn eine App ihren Stream kurz neu startet.",
    "Never (keep it on)": "Nie (anlassen)",
    "Right away": "Sofort",
    "After {n} seconds": ["Nach {n} Sekunde", "Nach {n} Sekunden"],
    "After {n} minutes": ["Nach {n} Minute", "Nach {n} Minuten"],
    "Virtual camera": "Virtuelle Kamera",
    "Output resolution": "Ausgabeauflösung",
    "What video apps receive. May be refused while an app is using the camera.":
      "Was Video-Apps empfangen. Kann abgelehnt werden, solange eine App die Kamera nutzt.",
    "Apply": "Anwenden",
    "Applying…": "Wende an…",
    "Cancel": "Abbrechen",
    "Rescan devices": "Geräte neu suchen",
    "Devices updated": "Geräte aktualisiert",
    "(virtual)": "(virtuell)",
    "(not found)": "(nicht gefunden)",
    "(not offered)": "(nicht angeboten)",
    "Auto": "Auto",
    "Auto ({format})": "Auto ({format})",
    "up to {n} fps": "bis zu {n} fps",

    // Preview, help, features
    "vcam is not reachable": "vcam ist nicht erreichbar",
    "Preview off: this page doesn't use the camera.": "Vorschau aus: Diese Seite nutzt die Kamera nicht.",
    "Help: {what}": "Hilfe: {what}",
    "Features": "Funktionen",
    "Features switched off are hidden and have no effect. Their settings are kept.":
      "Ausgeschaltete Funktionen sind ausgeblendet und wirkungslos. Ihre Einstellungen bleiben erhalten.",
    "Restore the defaults": "Standardwerte wiederherstellen",
    "on by default": "standardmäßig an",
    "off by default": "standardmäßig aus",
    "Background blur": "Hintergrundunschärfe",
    "The Blur mode.": "Der Modus Unschärfe.",
    "The Image mode: an image, animation or video behind you.": "Der Modus Bild: ein Bild, eine Animation oder ein Video hinter Ihnen.",
    "Backgrounds from a link": "Hintergründe von einem Link",
    "Downloaded once or updated at regular intervals, and favorite links. Needs the background image.":
      "Einmal heruntergeladen oder regelmäßig aktualisiert, und favorisierte Links. Braucht das Hintergrundbild.",
    "Images in the background: the maneki-nekos and your own.": "Bilder im Hintergrund: die Maneki-nekos und Ihre eigenen.",
    "Face decorations": "Gesichtsdekorationen",
    "Sunglasses, hats, a beard… following each face.": "Sonnenbrillen, Hüte, ein Bart… die jedem Gesicht folgen.",
    "Face decoration debug": "Debug der Gesichtsdekoration",
    "Shows what the face detector finds. Needs the face decorations.": "Zeigt, was die Gesichtserkennung findet. Braucht die Gesichtsdekorationen.",
    "Model choice": "Modellwahl",
    "Choosing between RVM and MediaPipe. Switched off, the model in use is kept.": "Wahl zwischen RVM und MediaPipe. Ausgeschaltet bleibt das aktive Modell.",
    "Title bar": "Titelleiste",
    "The bar at the top of this page, with the API docs link.": "Die Leiste oben auf dieser Seite, mit dem Link zur API-Doku.",
    "The Status panel: frame rate, timings, devices and model in use.": "Das Status-Feld: Bildrate, Zeiten, Geräte und aktives Modell.",
  },
};

/// The page's language: "en", "fr" or "de".
let lang = "en";

/// The language for a setting: "auto" (or nothing) follows the browser's languages.
function chooseLanguage(setting) {
  if (setting && setting !== "auto") return LANGUAGES[setting] ? setting : "en";
  return browserLanguage();
}
function browserLanguage() {
  for (const tag of navigator.languages || [navigator.language]) {
    const code = String(tag || "").slice(0, 2).toLowerCase();
    if (LANGUAGES[code]) return code;
  }
  return "en";
}

/// Fills in {name} with vars.name; numbers are written the language's way (1,5 in French).
function fillIn(text, vars) {
  if (!vars) return text;
  return text.replace(/\{(\w+)\}/g, (m, k) => {
    if (!(k in vars)) return m;
    const v = vars[k];
    return typeof v === "number" ? v.toLocaleString(lang, { maximumFractionDigits: 2 }) : String(v);
  });
}

/// `text` (English) in the page's language, with its {names} filled in.
function tr(text, vars) {
  let s = lang === "en" ? undefined : TRANSLATIONS[lang]?.[text];
  if (Array.isArray(s)) s = s[s.length - 1];
  return fillIn(s ?? text, vars);
}

/// A text with a number: `one` (English singular) or `other` (English plural, the key), in the
/// page's language; {n} is the number.
function trn(n, one, other, vars) {
  const forms = lang === "en" ? null : TRANSLATIONS[lang]?.[other];
  let s;
  if (Array.isArray(forms)) s = new Intl.PluralRules(lang).select(n) === "one" ? forms[0] : forms[1];
  else s = forms ?? (n === 1 ? one : other);
  return fillIn(s, { n, ...vars });
}

/// Translates the page's fixed texts: text nodes, and the title, aria-label, placeholder and alt
/// attributes. Run once, on the English markup.
function translatePage(root = document.body) {
  document.documentElement.lang = lang;
  if (lang === "en") return;
  const table = TRANSLATIONS[lang] || {};
  const lookUp = (text) => {
    const v = table[text];
    return Array.isArray(v) ? v[v.length - 1] : v;
  };
  const walker = document.createTreeWalker(root, NodeFilter.SHOW_TEXT, {
    acceptNode: (n) => n.parentElement.closest("script, style") ? NodeFilter.FILTER_REJECT : NodeFilter.FILTER_ACCEPT,
  });
  const nodes = [];
  while (walker.nextNode()) nodes.push(walker.currentNode);
  for (const node of nodes) {
    const raw = node.nodeValue;
    const text = raw.replace(/\s+/g, " ").trim();
    if (!text) continue;
    const done = lookUp(text);
    if (done === undefined) continue;
    // Keep the spaces around it (they separate it from the next element).
    const lead = /^\s/.test(raw) ? " " : "", trail = /\s$/.test(raw) ? " " : "";
    node.nodeValue = lead + done + trail;
  }
  for (const attr of ["title", "aria-label", "placeholder", "alt"]) {
    for (const el of root.querySelectorAll(`[${attr}]`)) {
      const done = lookUp(el.getAttribute(attr));
      if (done !== undefined) el.setAttribute(attr, done);
    }
  }
}
