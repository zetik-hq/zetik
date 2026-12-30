# Thermal Label Printing

Page de la boutique : `static/description/index.html`, et `store/index-20.0.html` pour Odoo 20.0 (en anglais, comme l'exige Odoo Apps). Version 1.1.1 pour les versions d'Odoo citées dans `scripts/erp_store_assets.py`.

![Icône](../static/description/icon.png)
![Bannière](../static/description/banner.png)

## Résumé

Des étiquettes ZPL nettes depuis Odoo, avec le résultat de chaque impression dans le fil de discussion. Nécessite Zetik Edge sur une machine Linux.

## Description

Odoo place le code-barres d'une étiquette PDF dans le fichier sous forme d'image. Cette image est ensuite redimensionnée aux points de l'imprimante thermique. Les barres peuvent perdre leur largeur exacte et devenir floues, et un lecteur peut refuser l'étiquette. Avec ce module, Zetik Edge dessine chaque barre sur des points entiers de l'imprimante et envoie l'étiquette en ZPL II.

Par défaut, une étiquette PDF quitte Odoo sous forme de téléchargement. Ensuite, Odoo ne sait pas si elle a été imprimée. Avec ce module, si l'enregistrement a un fil de discussion, chaque impression y ajoute une note : imprimée, ou en échec avec la raison. Un travail en échec a un bouton Retry dans la liste Print Jobs.

Choisissez un modèle d'étiquette, associez un champ Odoo à chaque variable, puis vérifiez l'aperçu sur un enregistrement réel avant d'imprimer. Un superviseur peut réimprimer une étiquette en indiquant un motif, et cette réimpression est tracée elle aussi.

Pour connecter Odoo, collez une clé d'appairage à usage unique fournie par Zetik Edge. Chaque travail part ensuite vers le premier groupe d'imprimantes défini sur l'utilisateur, le poste de travail, le type d'opération, l'emplacement ou l'entrepôt. Si aucun n'est défini, celui de la règle s'applique.

Formats de sortie : ZPL II (Zebra) et PDF/A.

## Captures d'écran

Prises sur Odoo 18 en anglais, avec des données de démonstration.

![Règle de correspondance avec l'éditeur de champs et l'aperçu de l'étiquette](../static/description/label_mapper_screenshot.png)
![Colis avec ses impressions Zetik dans le fil de discussion](../static/description/pallet_chatter.png)
![Liste des travaux d'impression](../static/description/print_jobs.png)
![Nœud Zetik Edge après l'appairage](../static/description/edge_node.png)

## Prérequis

- Zetik Edge sur une machine Linux, sur le même réseau que les imprimantes. Le processeur est x86_64 ou arm64. Zetik Edge est le serveur d'impression qui génère les étiquettes et pilote les imprimantes. Son édition Community est open source.
- Une imprimante thermique sur votre réseau qui lit le ZPL II. Les imprimantes USB ne sont pas prises en charge.
- Odoo Community ou Enterprise avec l'application Inventaire.
- Odoo hébergé sur Odoo.sh ou sur votre propre serveur. Odoo Online ne peut pas faire fonctionner Zetik, car il n'accepte pas les modules de l'Odoo Apps Store.
- Si Odoo ne peut pas joindre votre réseau, comme sur Odoo.sh, un serveur zetik-relay que vous hébergez. Zetik Edge s'y connecte de l'intérieur : vous n'ouvrez aucun port entrant.

## Documentation

https://docs.zetik.io/connect-your-erp-or-machines/odoo/

## Données envoyées à Zetik Edge

Quand vous imprimez une étiquette ou affichez son aperçu, Odoo envoie au nœud Zetik Edge appairé le groupe d'imprimantes, le modèle, les valeurs des champs associés et les options de sortie. Ces champs peuvent contenir des données personnelles, par exemple une adresse de livraison. Zetik Edge renvoie l'état du travail. En mode relais, ces échanges passent par le relais que vous avez configuré.

## Un message après la première impression

Quand la première étiquette d'une base de données est imprimée, l'utilisateur qui a lancé l'impression voit un message dans Odoo. Il indique où nous en parler : notre discussion GitHub, ou oss@zetik.io. Il apparaît une seule fois par base de données. Le message n'envoie rien. La discussion ne s'ouvre que si l'utilisateur clique sur le bouton.

## Licence et support

LGPL-3. Contact : oss@zetik.io.
