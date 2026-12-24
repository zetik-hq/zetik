# Zetik Print Connector

Version 2.0.0 for Dolibarr 18 or later and PHP 8.1 or later.

![Icon](../img/icon.png)
![Banner](../img/banner.png)

## Summary

Print labels from Dolibarr documents with your own Zetik Edge print server.

## Description

Paste a single-use pairing key from Zetik Edge on the module setup page. Dolibarr receives its own API key, and Test Zetik Edge Connection confirms that the node answers.

The same page holds the default printer pool, the default output format, and the mapping between Dolibarr events and label templates.

The Print Zetik Label button prints a label from the card of a product, or of a validated shipment, customer order, or manufacturing order.

Labels can also print on their own when a shipment or customer order is validated, when a product or manufacturing order is modified, or when stock moves. You turn on each event separately. If a print fails, Dolibarr keeps the document and shows a warning.

## Screenshots

Taken on Dolibarr 20 with demonstration data.

![Setup page after pairing with Zetik Edge](../img/screenshots/pairing.png)
![Setup page after a successful connection test](../img/screenshots/connection_test.png)
![Customer order after a click on Print Zetik Label](../img/screenshots/print_label.png)

## Requirements

- A running Zetik Edge node. Zetik Edge is the print server that renders the labels and talks to the printers. You install it on your own network. Its Community edition is open source.
- No Composer package is needed.

## Data sent to Zetik Edge

Pairing sends the pairing key and the connector name. A print request contains the printer pool, the template, fields of the document such as its reference and quantity, the values of the fields you mapped, and the output options. The Print Zetik Label button also sends the Dolibarr login of the user who clicked. Document fields can hold personal data, such as a customer name. In relay mode, this traffic passes through the relay you configured.

## License and support

GPL-3.0-or-later. Contact: oss@zetik.io.
