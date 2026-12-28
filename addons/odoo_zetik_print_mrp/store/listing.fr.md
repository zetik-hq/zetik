# Thermal Labels: MRP

Page de la boutique : `static/description/index.html` (en anglais, comme l'exige Odoo Apps). Version 1.1.0 pour les versions d'Odoo citées dans `scripts/erp_store_assets.py`.

![Icône](../static/description/icon.png)
![Bannière](../static/description/banner.png)

## Résumé

Pesez une unité finie et imprimez son étiquette depuis l'ordre de travail, sur l'imprimante de son poste de travail.

## Description

Odoo place le code-barres d'une étiquette PDF dans le fichier sous forme d'image. Une fois l'image redimensionnée aux points d'une imprimante thermique, les barres peuvent devenir floues et un lecteur peut les refuser. Par défaut, le PDF quitte aussi Odoo sous forme de téléchargement : Odoo ne sait donc pas si l'étiquette a été imprimée. Avec ce module, Zetik Edge dessine chaque barre sur des points entiers de l'imprimante, et le résultat est inscrit dans le fil de discussion de l'ordre de fabrication.

Le formulaire de l'ordre de travail lit la balance, indique si le poids est stable et imprime l'étiquette. Sans balance, saisissez le poids ou utilisez le poids théorique.

Définissez le groupe d'imprimantes et la balance sur le poste de travail. Ses ordres de travail s'y impriment par défaut.

## Captures d'écran

Prises sur Odoo 18 en anglais, avec des données de démonstration et une balance simulée.

![Ordre de travail avec le panneau de pesée et d'étiquetage](../static/description/weigh_and_label_screenshot.png)
![Poste de travail avec son groupe d'imprimantes et sa balance](../static/description/work_center.png)

## Prérequis

- Le module Thermal Label Printing et l'application Fabrication d'Odoo. Ce module s'installe de lui-même quand les deux sont présents.
- Zetik Edge sur une machine Linux, sur le même réseau que les imprimantes. C'est le serveur d'impression qui génère les étiquettes.
- Une imprimante thermique sur votre réseau qui lit le ZPL II. Les imprimantes USB ne sont pas prises en charge.
- Pour lire les poids, une balance reliée à Zetik Edge.
- Odoo hébergé sur Odoo.sh ou sur votre propre serveur. Odoo Online ne peut pas faire fonctionner Zetik, car il n'accepte pas les modules de l'Odoo Apps Store.
- Si Odoo ne peut pas joindre votre réseau, comme sur Odoo.sh, un serveur zetik-relay que vous hébergez.

## Documentation

https://docs.zetik.io/connect-your-erp-or-machines/odoo/

## Données envoyées à Zetik Edge

Odoo envoie au nœud Zetik Edge appairé le groupe d'imprimantes, le modèle, les valeurs des champs associés, le poids mesuré et les options de sortie. Il lit les valeurs de la balance sur ce même nœud.

## Licence et support

LGPL-3. Contact : oss@zetik.io.
