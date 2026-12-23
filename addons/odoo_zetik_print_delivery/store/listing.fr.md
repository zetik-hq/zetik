# Zetik Print pour les livraisons Odoo

Page de la boutique : `static/description/index.html` (en anglais, comme l'exige Odoo Apps). Version 1.0.0 pour Odoo 16, 17, 18 et 19.

![Icône](../static/description/icon.png)
![Bannière](../static/description/banner.png)

## Résumé

Imprimez l'étiquette colis à la validation de la livraison, avec le bon de livraison A4 d'Odoo.

## Description

Limitez une règle d'impression aux transporteurs de votre choix : chacun a alors son modèle d'étiquette et son groupe d'imprimantes. Une case à cocher ajoute le bon de livraison A4.

La validation du transfert lance l'impression. Vous pouvez aussi imprimer vous-même depuis le transfert.

## Captures d'écran

Prises sur Odoo 18 en anglais, avec des données de démonstration. Le transporteur affiché est fictif.

![Règle d'impression avec un filtre par transporteur et l'option bon de livraison A4](../static/description/delivery_rule_screenshot.png)
![Ordre de livraison avec le bouton Print Zetik Labels](../static/description/delivery_order.png)

## Prérequis

- Le module Zetik Industrial Thermal Printing et le module Livraison d'Odoo. Ce module s'installe de lui-même quand les deux sont présents.
- Un nœud Zetik Edge en service : c'est le serveur d'impression que vous installez sur votre propre réseau.

## Données envoyées à Zetik Edge

Odoo envoie au nœud Zetik Edge appairé le groupe d'imprimantes, le modèle, les valeurs des champs associés et les options de sortie. Sur une étiquette colis, ces valeurs comprennent en général le nom et l'adresse du destinataire.

## Licence et support

LGPL-3. Contact : oss@zetik.io.
