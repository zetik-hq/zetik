# Zetik Print Connector

Version 2.0.0 pour Dolibarr 18 ou plus et PHP 8.1 ou plus.

![Icône](../img/icon.png)
![Bannière](../img/banner.png)

## Résumé

Imprimez des étiquettes depuis vos documents Dolibarr avec votre propre serveur d'impression Zetik Edge.

## Description

Collez une clé d'appairage à usage unique fournie par Zetik Edge dans la page de configuration du module. Dolibarr reçoit sa propre clé d'API, et Test Zetik Edge Connection confirme que le nœud répond.

La même page contient le groupe d'imprimantes par défaut, le format de sortie par défaut et la correspondance entre les événements Dolibarr et les modèles d'étiquettes.

Le bouton Print Zetik Label imprime une étiquette depuis la fiche d'un produit, ou d'une expédition, d'une commande client ou d'un ordre de fabrication validé.

Les étiquettes peuvent aussi s'imprimer seules à la validation d'une expédition ou d'une commande client, à la modification d'un produit ou d'un ordre de fabrication, ou lors d'un mouvement de stock. Vous activez chaque événement séparément. Si une impression échoue, Dolibarr conserve le document et affiche un avertissement.

## Captures d'écran

Prises sur Dolibarr 20 en anglais, avec des données de démonstration.

![Page de configuration après l'appairage avec Zetik Edge](../img/screenshots/pairing.png)
![Page de configuration après un test de connexion réussi](../img/screenshots/connection_test.png)
![Commande client après un clic sur Print Zetik Label](../img/screenshots/print_label.png)

## Prérequis

- Un nœud Zetik Edge en service. Zetik Edge est le serveur d'impression qui génère les étiquettes et pilote les imprimantes. Vous l'installez sur votre propre réseau. Son édition Community est open source.
- Aucun paquet Composer n'est nécessaire.

## Données envoyées à Zetik Edge

L'appairage envoie la clé d'appairage et le nom du connecteur. Une demande d'impression contient le groupe d'imprimantes, le modèle, des champs du document comme sa référence et sa quantité, les valeurs des champs associés et les options de sortie. Le bouton Print Zetik Label envoie aussi l'identifiant Dolibarr de l'utilisateur qui a cliqué. Les champs du document peuvent contenir des données personnelles, par exemple un nom de client. En mode relais, ces échanges passent par le relais que vous avez configuré.

## Licence et support

GPL-3.0-or-later. Contact : oss@zetik.io.
