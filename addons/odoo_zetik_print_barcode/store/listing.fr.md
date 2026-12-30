# Thermal Labels: Barcode

Page de la boutique : `static/description/index.html` (en anglais, comme l'exige Odoo Apps). Version 1.1.1 pour les versions d'Odoo citées dans `scripts/erp_store_assets.py`.

![Icône](../static/description/icon.png)
![Bannière](../static/description/banner.png)

## Résumé

Imprimez et relancez des étiquettes depuis le pied de page de l'application Code-barres, et voyez le résultat sans quitter l'opération.

## Description

Odoo place le code-barres d'une étiquette PDF dans le fichier sous forme d'image. Une fois l'image redimensionnée aux points d'une imprimante thermique, les barres peuvent devenir floues et un lecteur peut les refuser. Par défaut, le PDF quitte aussi Odoo sous forme de téléchargement : Odoo ne sait donc pas si l'étiquette a été imprimée.

Ce module ajoute un bouton d'impression à l'application Code-barres. Zetik Edge dessine chaque barre sur des points entiers de l'imprimante, et l'opérateur voit le résultat sur le même écran.

- Un bouton Zetik Print dans le pied de page d'une opération Code-barres.
- Un bouton Retry Print quand un travail échoue.
- Une notification avec le résultat, sans rechargement de la page.

## Captures d'écran

Cette image montre l'écran de supervision de Zetik Edge, le serveur d'impression qui reçoit les travaux. Ce n'est pas une capture de l'application Code-barres d'Odoo.

![Écran de supervision de Zetik Edge avec trois groupes d'imprimantes](../static/description/edge_cockpit_screenshot.png)

## Prérequis

- Le module Thermal Label Printing.
- Odoo Enterprise avec l'application Code-barres. Ce module ne s'installe pas sur Odoo Community.
- Zetik Edge sur une machine Linux, sur le même réseau que les imprimantes. C'est le serveur d'impression qui génère les étiquettes.
- Une imprimante thermique sur votre réseau qui lit le ZPL II. Les imprimantes USB ne sont pas prises en charge.
- Odoo hébergé sur Odoo.sh ou sur votre propre serveur. Odoo Online ne peut pas faire fonctionner Zetik, car il n'accepte pas les modules de l'Odoo Apps Store.
- Si Odoo ne peut pas joindre votre réseau, comme sur Odoo.sh, un serveur zetik-relay que vous hébergez.

## Documentation

https://docs.zetik.io/connect-your-erp-or-machines/odoo/

## Données envoyées à Zetik Edge

Odoo envoie au nœud Zetik Edge appairé le groupe d'imprimantes, le modèle, les valeurs des champs associés et les options de sortie. Zetik Edge renvoie l'état du travail.

## Licence et support

LGPL-3. Contact : oss@zetik.io.
