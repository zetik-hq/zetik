# Zetik Print pour la Fabrication Odoo

Page de la boutique : `static/description/index.html` (en anglais, comme l'exige Odoo Apps). Version 1.0.0 pour Odoo 16, 17, 18 et 19.

![Icône](../static/description/icon.png)
![Bannière](../static/description/banner.png)

## Résumé

Pesez une unité finie et imprimez son étiquette depuis l'ordre de travail.

## Description

Le formulaire de l'ordre de travail lit la balance, indique si le poids est stable et imprime l'étiquette. Sans balance, saisissez le poids ou utilisez le poids théorique.

Définissez le groupe d'imprimantes et la balance sur le poste de travail. Ses ordres de travail s'y impriment par défaut.

## Captures d'écran

Prises sur Odoo 18 en anglais, avec des données de démonstration et une balance simulée.

![Ordre de travail avec le panneau de pesée et d'étiquetage](../static/description/weigh_and_label_screenshot.png)
![Poste de travail avec son groupe d'imprimantes et sa balance](../static/description/work_center.png)

## Prérequis

- Le module Zetik Industrial Thermal Printing et l'application Fabrication d'Odoo. Ce module s'installe de lui-même quand les deux sont présents.
- Un nœud Zetik Edge en service : c'est le serveur d'impression que vous installez sur votre propre réseau.
- Pour lire les poids, une balance reliée à Zetik Edge.

## Données envoyées à Zetik Edge

Odoo envoie au nœud Zetik Edge appairé le groupe d'imprimantes, le modèle, les valeurs des champs associés, le poids mesuré et les options de sortie. Il lit les valeurs de la balance sur ce même nœud.

## Licence et support

LGPL-3. Contact : oss@zetik.io.
