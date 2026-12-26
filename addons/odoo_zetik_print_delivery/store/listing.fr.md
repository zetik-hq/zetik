# Zetik Print pour les livraisons Odoo

Page de la boutique : `static/description/index.html` (en anglais, comme l'exige Odoo Apps). Version 1.0.1 pour Odoo 16, 17, 18 et 19.

![Icône](../static/description/icon.png)
![Bannière](../static/description/banner.png)

## Résumé

Imprimez les étiquettes colis à la validation de la livraison, avec des règles d'impression par transporteur.

## Description

Limitez une règle d'impression aux transporteurs de votre choix : chacun a alors son modèle d'étiquette et son groupe d'imprimantes. Une case à cocher ajoute le bon de livraison A4 d'Odoo au bouton d'impression manuel.

La validation du transfert imprime les étiquettes de chaque règle qui correspond. Vous pouvez aussi les imprimer vous-même avec le bouton Print Zetik Labels.

Avec l'option de la règle, vous obtenez aussi le bon de livraison A4 d'Odoo quand vous cliquez sur Print Zetik Labels. La validation du transfert n'imprime que les étiquettes. À partir d'Odoo 17.0, pour imprimer le bon à la validation, cochez Delivery Slip dans l'onglet Hardware du type d'opération d'Odoo. Sur Odoo 16.0, le bon ne sort pas tout seul : Odoo 16.0 n'a pas d'option pour cela.

## Captures d'écran

Prises sur Odoo 18 en anglais, avec des données de démonstration. Le transporteur affiché est fictif.

![Règle d'impression avec un filtre par transporteur et l'option qui ajoute le bon de livraison A4 au bouton manuel](../static/description/delivery_rule_screenshot.png)
![Ordre de livraison avec le bouton Print Zetik Labels](../static/description/delivery_order.png)

## Prérequis

- Le module Zetik Industrial Thermal Printing et le module Livraison d'Odoo. Ce module s'installe de lui-même quand les deux sont présents.
- Un nœud Zetik Edge en service : c'est le serveur d'impression que vous installez sur votre propre réseau.

## Données envoyées à Zetik Edge

Odoo envoie au nœud Zetik Edge appairé le groupe d'imprimantes, le modèle, les valeurs des champs associés et les options de sortie. Sur une étiquette colis, ces valeurs comprennent en général le nom et l'adresse du destinataire.

## Licence et support

LGPL-3. Contact : oss@zetik.io.
