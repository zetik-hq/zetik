# Zetik Print pour l'application Code-barres d'Odoo

Page de la boutique : `static/description/index.html` (en anglais, comme l'exige Odoo Apps). Version 1.0.0 pour Odoo 16, 17, 18 et 19.

![Icône](../static/description/icon.png)
![Bannière](../static/description/banner.png)

## Résumé

Imprimez et relancez des étiquettes depuis le pied de page de l'application Code-barres, sans quitter l'opération.

## Description

- Un bouton Zetik Print dans le pied de page d'une opération Code-barres.
- Un bouton Retry Print quand un travail échoue.
- Une notification avec le résultat, sans rechargement de la page.

## Captures d'écran

Cette image montre l'écran de supervision de Zetik Edge, le serveur d'impression qui reçoit les travaux. Ce n'est pas une capture de l'application Code-barres d'Odoo.

![Écran de supervision de Zetik Edge avec trois groupes d'imprimantes](../static/description/edge_cockpit_screenshot.png)

## Prérequis

- Odoo Enterprise avec l'application Code-barres. Ce module ne s'installe pas sur Odoo Community.
- Le module Zetik Industrial Thermal Printing.
- Un nœud Zetik Edge en service : c'est le serveur d'impression que vous installez sur votre propre réseau.

## Données envoyées à Zetik Edge

Odoo envoie au nœud Zetik Edge appairé le groupe d'imprimantes, le modèle, les valeurs des champs associés et les options de sortie. Zetik Edge renvoie l'état du travail.

## Licence et support

LGPL-3. Contact : oss@zetik.io.
