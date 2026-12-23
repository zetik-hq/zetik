# Zetik Industrial Thermal Printing

Page de la boutique : `static/description/index.html` (en anglais, comme l'exige Odoo Apps). Version 1.0.0 pour Odoo 16, 17, 18 et 19.

![Icône](../static/description/icon.png)
![Bannière](../static/description/banner.png)

## Résumé

Imprimez des étiquettes GS1 et SSCC-18 depuis Odoo sur vos propres imprimantes thermiques.

## Description

Choisissez un modèle d'étiquette, associez un champ Odoo à chaque variable, puis vérifiez l'aperçu sur un enregistrement réel avant d'imprimer.

Chaque impression est inscrite dans le fil de discussion de l'enregistrement. Un superviseur peut réimprimer une étiquette en indiquant un motif, et cette réimpression est tracée elle aussi.

Pour connecter Odoo, collez une clé d'appairage à usage unique fournie par Zetik Edge. Chaque travail part ensuite vers le premier groupe d'imprimantes défini sur l'utilisateur, le poste de travail, le type d'opération, l'emplacement ou l'entrepôt. Si aucun n'est défini, celui de la règle s'applique.

Formats de sortie : ZPL II (Zebra), TSPL2 (TSC), SBPL (SATO), DPL (Datamax) et PDF/A.

## Captures d'écran

Prises sur Odoo 18 en anglais, avec des données de démonstration.

![Règle de correspondance avec l'éditeur de champs et l'aperçu de l'étiquette](../static/description/label_mapper_screenshot.png)
![Colis avec ses impressions Zetik dans le fil de discussion](../static/description/pallet_chatter.png)
![Liste des travaux d'impression](../static/description/print_jobs.png)
![Nœud Zetik Edge après l'appairage](../static/description/edge_node.png)

## Prérequis

- Odoo Community ou Enterprise avec l'application Inventaire.
- Un nœud Zetik Edge en service. Zetik Edge est le serveur d'impression qui génère les étiquettes et pilote les imprimantes. Vous l'installez sur votre propre réseau. Son édition Community est open source.

## Données envoyées à Zetik Edge

Quand vous imprimez une étiquette ou affichez son aperçu, Odoo envoie au nœud Zetik Edge appairé le groupe d'imprimantes, le modèle, les valeurs des champs associés et les options de sortie. Ces champs peuvent contenir des données personnelles, par exemple une adresse de livraison. Zetik Edge renvoie l'état du travail. En mode relais, ces échanges passent par le relais que vous avez configuré.

## Licence et support

LGPL-3. Contact : oss@zetik.io.
