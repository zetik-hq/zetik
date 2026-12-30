# Zetik Print

Version 1.0.2 pour ERPNext et Frappe 14 ou plus. Catégorie : Stock.

![Icône](../erpnext_zetik_print/public/images/icon.png)
![Bannière](../erpnext_zetik_print/public/images/banner.png)

## Résumé

Imprimez des étiquettes thermiques GS1 depuis vos stocks, lots et livraisons

## Description

Un bouton Print Label apparaît sur Delivery Note, Stock Entry, Purchase Receipt, Work Order, Batch, Serial No et Item. L'impression peut aussi être automatique : à la validation d'un bon de livraison, d'un mouvement de stock, d'un reçu d'achat ou d'un ordre de fabrication, à la création d'un lot ou d'un numéro de série, ou quand un article est créé ou que les données de son étiquette changent. Vous définissez la règle de chaque cas.

Pour connecter un site, collez dans Zetik Print Settings une clé d'appairage à usage unique fournie par Zetik Edge. La clé d'API et le secret de webhook sont conservés dans des champs Password chiffrés. Test Connection indique combien de groupes d'imprimantes le site peut joindre.

Vous choisissez le groupe d'imprimantes, le modèle d'étiquette et le champ ERPNext associé à chaque variable.

## Captures d'écran

Prises sur ERPNext 15 en anglais, avec des données de démonstration.

![Zetik Print Settings après un test de connexion réussi](../erpnext_zetik_print/public/images/screenshots/settings.png)
![Fiche de lot après l'impression d'une étiquette](../erpnext_zetik_print/public/images/screenshots/print_label.png)
![Bon de livraison avec le bouton Print Label](../erpnext_zetik_print/public/images/screenshots/delivery_note.png)

## Prérequis

- Un nœud Zetik Edge en service. Zetik Edge est le serveur d'impression qui génère les étiquettes et pilote les imprimantes. Vous l'installez sur votre propre réseau. Son édition Community est open source.
- Un site hébergé sur Frappe Cloud ne peut pas joindre directement un réseau local : utilisez le mode relais.

## Données envoyées à Zetik Edge

À chaque impression, ERPNext envoie au nœud Zetik Edge appairé le groupe d'imprimantes, le modèle, les valeurs des champs associés et les options de sortie. Ces champs peuvent contenir des données personnelles, par exemple un nom de client. Zetik Edge renvoie l'état du travail. En mode relais, ces échanges passent par le relais que vous avez configuré.

## Licence et support

GPL-3.0-or-later. Contact : oss@zetik.io.
