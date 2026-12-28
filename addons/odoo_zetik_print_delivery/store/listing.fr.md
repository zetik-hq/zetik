# Thermal Labels: Delivery

Page de la boutique : `static/description/index.html` (en anglais, comme l'exige Odoo Apps). Version 1.1.0 pour les versions d'Odoo citées dans `scripts/erp_store_assets.py`.

![Icône](../static/description/icon.png)
![Bannière](../static/description/banner.png)

## Résumé

Imprimez les étiquettes colis à la validation de la livraison, avec des règles d'impression par transporteur.

## Description

Odoo place le code-barres d'une étiquette PDF dans le fichier sous forme d'image. Une fois l'image redimensionnée aux points d'une imprimante thermique, les barres peuvent devenir floues et un lecteur peut les refuser. Par défaut, le PDF quitte aussi Odoo sous forme de téléchargement : Odoo ne sait donc pas si l'étiquette a été imprimée. Avec ce module, Zetik Edge dessine chaque barre sur des points entiers de l'imprimante, et le résultat est inscrit dans le fil de discussion du transfert.

Limitez une règle d'impression aux transporteurs de votre choix : chacun a alors son modèle d'étiquette et son groupe d'imprimantes. Une case à cocher ajoute le bon de livraison A4 d'Odoo au bouton d'impression manuel.

La validation du transfert imprime les étiquettes de chaque règle qui correspond. Vous pouvez aussi les imprimer vous-même avec le bouton Print Zetik Labels.

Avec l'option de la règle, vous obtenez aussi le bon de livraison A4 d'Odoo quand vous cliquez sur Print Zetik Labels. La validation du transfert n'imprime que les étiquettes. À partir d'Odoo 17.0, pour imprimer le bon à la validation, cochez Delivery Slip dans l'onglet Hardware du type d'opération d'Odoo. Sur Odoo 16.0, le bon ne sort pas tout seul : Odoo 16.0 n'a pas d'option pour cela.

## Captures d'écran

Prises sur Odoo 18 en anglais, avec des données de démonstration. Le transporteur affiché est fictif.

![Règle d'impression avec un filtre par transporteur et l'option qui ajoute le bon de livraison A4 au bouton manuel](../static/description/delivery_rule_screenshot.png)
![Ordre de livraison avec le bouton Print Zetik Labels](../static/description/delivery_order.png)

## Prérequis

- Le module Thermal Label Printing, et l'option Méthodes de livraison (Delivery Methods) de l'application Inventaire. Ce module s'installe de lui-même quand les deux sont actifs.
- Zetik Edge sur une machine Linux, sur le même réseau que les imprimantes. C'est le serveur d'impression qui génère les étiquettes.
- Une imprimante thermique sur votre réseau qui lit le ZPL II. Les imprimantes USB ne sont pas prises en charge.
- Odoo hébergé sur Odoo.sh ou sur votre propre serveur. Odoo Online ne peut pas faire fonctionner Zetik, car il n'accepte pas les modules de l'Odoo Apps Store.
- Si Odoo ne peut pas joindre votre réseau, comme sur Odoo.sh, un serveur zetik-relay que vous hébergez.

## Documentation

https://docs.zetik.io/connect-your-erp-or-machines/odoo/

## Données envoyées à Zetik Edge

Odoo envoie au nœud Zetik Edge appairé le groupe d'imprimantes, le modèle, les valeurs des champs associés et les options de sortie. Sur une étiquette colis, ces valeurs comprennent en général le nom et l'adresse du destinataire.

## Licence et support

LGPL-3. Contact : oss@zetik.io.
