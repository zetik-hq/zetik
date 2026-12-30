# Zetik Print

Version 1.0.2 for ERPNext and Frappe 14 or later. Category: Stock.

![Icon](../erpnext_zetik_print/public/images/icon.png)
![Banner](../erpnext_zetik_print/public/images/banner.png)

## Summary

Print GS1 thermal labels from stock, batch and delivery forms

## Description

A Print Label button appears on Delivery Note, Stock Entry, Purchase Receipt, Work Order, Batch, Serial No and Item. Printing can also be automatic: when a delivery note, stock entry, purchase receipt or work order is submitted, when a batch or serial number is created, or when an item is created or its label data changes. You set the rule for each case.

To connect a site, paste a single-use pairing key from Zetik Edge in Zetik Print Settings. The API key and the webhook secret are stored in encrypted Password fields. Test Connection shows how many printer pools the site can reach.

You choose the printer pool, the label template and the ERPNext field behind each label variable.

## Screenshots

Taken on ERPNext 15 with demonstration data.

![Zetik Print Settings after a successful connection test](../erpnext_zetik_print/public/images/screenshots/settings.png)
![Batch form after printing one label](../erpnext_zetik_print/public/images/screenshots/print_label.png)
![Delivery Note with the Print Label button](../erpnext_zetik_print/public/images/screenshots/delivery_note.png)

## Requirements

- A running Zetik Edge node. Zetik Edge is the print server that renders the labels and talks to the printers. You install it on your own network. Its Community edition is open source.
- A site on Frappe Cloud cannot reach a local network directly: use the relay mode.

## Data sent to Zetik Edge

For each print, ERPNext sends the printer pool, the template, the values of the fields you mapped, and the output options to the Zetik Edge node you paired. Mapped fields can hold personal data, such as a customer name. Zetik Edge returns the job status. In relay mode, this traffic passes through the relay you configured.

## License and support

GPL-3.0-or-later. Contact: oss@zetik.io.
