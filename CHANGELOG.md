# Changelog

All notable changes to Zetik are documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

## [1.4.1] - 2026-12-30

This release repairs prints that did not start in Odoo and ERPNext, and shows why Zetik Edge refused one. The parcel label now accepts postal codes that contain a space, and a printer registered by host name no longer stops Zetik Edge from starting.

Before you update:

- In Odoo, mapping rules set to one label per line or one label per unit printed nothing until now. They start to print after the update. If you do not want that, turn these rules off first.
- Update the Odoo core, Barcode, and Manufacturing addons together. Barcode and Manufacturing `1.1.1` need the core addon at `1.1.1`.
- To print postal codes with a space, update Zetik Edge first, then send the new parcel label template to it. The template that you already have does not change by itself.

### Changed

- **Addon versions**: The Odoo core, Barcode, and Manufacturing addons move to `1.1.1`, after the Odoo version: `18.0.1.1.1` on Odoo 18.0, for example. The Delivery addon stays at `1.1.0`. ERPNext moves to `1.0.2` and Dolibarr to `2.0.1`.
- **Workspace and SBOM versions**: The Rust workspace, the ten package manifests, the Docker Compose files, and the CycloneDX SBOM move to `1.4.1`.

### Fixed

- **Odoo menu for a pairing key (`apps/edge-ui/src/components/ApiKeysPanel.tsx`)**: After you generate a pairing key, the Edge dashboard sent you to an Odoo settings page that does not exist. It now names Zetik Print → Configuration → Edge Nodes (`#439`).
- **Reason of a refused print in Odoo and Dolibarr (`addons/odoo_zetik_print/core/zetik_client.py`, `addons/dolibarr_zetik_print/class/ZetikEdgeClient.php`)**: When Zetik Edge refused a print, both modules showed only an error code, such as `HTTP 400: bad_request`. They now show the sentence that Zetik Edge sends with it, which names the barcode and what is wrong with its value (`#429`).
- **Postal codes with a space on the parcel label (`templates-catalog/logistics/parcel-shipping.zetik.json`, `crates/zetik-expr`)**: Zetik Edge refused the parcel label for a postal code such as `SW1A 1AA` or `114 55`. The barcode now leaves the space out, and the text keeps it. The template uses the new formula function `remove_spaces`, so an older Zetik Edge refuses it. A template that is already installed does not change by itself: see "Update the parcel label template" in the CLI reference (`#431`).
- **Automatic prints that do not start in Odoo (`addons/odoo_zetik_print/models/zetik_print_rule.py`, `addons/odoo_zetik_print/core/mapping_engine.py`)**: When a mapping rule had a wrong field path or no printer pool, nothing printed and Odoo said nothing. The record now gets a Chatter note that names the rule and the reason. For a work order, the note is on its manufacturing order. Validation, packing, and the other rules go on as before. Odoo also refuses to save a field path that does not exist. A rule that already has one still loads, and you can still change its other fields (`#430`).
- **One label per line or per unit in Odoo (`addons/odoo_zetik_print/core/mapping_engine.py`)**: A mapping rule with this setting never printed: Odoo stopped on `Expected singleton` for a record with several lines, and one line failed too. Each line now gives its label, or one label per unit.
- **Printer registered by host name (`crates/zetik-edge/src/store_ops.rs`, `crates/zetik-edge/src/print_pipeline.rs`)**: Zetik Edge saved a printer with a host name as its address, refused it, and then did not start again. It now refuses such a printer before it saves anything. An installation that already has one starts, shows the printer as faulted with a warning that names it, and prints on its other printers. The new route `DELETE /api/v1/pools/{pool_id}/printers/{printer_id}` removes a printer that has never printed a job. An inline coder with a host name could be saved but never print, and is now refused too (`#406`).
- **ERPNext documents with a space, a colon, or an accent in their name (`addons/erpnext_zetik_print/erpnext_zetik_print/core/idempotency.py`)**: A document such as the Item `SKU 5` or `CRÈME-1` could not be printed. It now prints, from the button and automatically, and the label shows its real name. Only the idempotency key of such a document has a new form, with the name percent-encoded: `erpnext:{site}:Item:encoded:SKU%205:reprint:{seq}`. The keys of all other documents stay the same (`#414`).

### Known limits

- The Odoo addons were tested with simulated printers, and the Barcode addon was not run, because it needs Odoo Enterprise. The ERPNext fix was tested without a real ERPNext server. The update of Odoo from 18.0 to 19.0 has still not been tried on a real database converted by Odoo's upgrade service. Make a backup and try the update on a copy first.
- On Odoo 20.0, weigh-and-label without a typed lot prints a label with an empty lot, and Odoo generates the lot later, when the order is closed. Type the lot before you print (`#398`).
- In weigh-and-label, the Manual Weight field of the work order form is read in the unit of the order and does not say so. Quantities in pounds can print with too many digits. From 19.0 on, a rule that maps `lot_producing_id` or `finished_lot_id` prints nothing: map `lot_name` instead (`#394`).
- Zetik Edge cannot change the address of a registered printer, and does not remove one that has already printed. If such a printer gets a new address, register it as a second printer (`#441`).
- `POST /api/v1/print/batch` does not apply the limit of 10,000 labels and 256 MiB of label copies that a single print job has (`#435`).
- Zetik Edge sends the Zebra status command `~HS` to TSPL2, SBPL, and DPL printers too. One that does not answer it could print a label twice, or print it and report a failure. This comes from reading the code and has not been tested on such a printer (`#402`).
- After a failover in a high-availability cluster, the new leader skips printers with an IPv6 address when it resumes the pending jobs. This also comes from reading the code (`#442`).
- Zetik Hub and Zetik Portal images that you build from source with Docker Compose show a placeholder page instead of the web interface. The release images are not affected (`#433`).

## [1.4.0] - 2026-12-29

This release brings the Odoo addons to Odoo 20.0, and makes the first label easier to get: one script sets up the first printer, and a printer simulator comes with the release files. It also repairs prints that failed without a trace in Odoo and ERPNext, and puts the web interfaces in the release files, where they were missing.

Before you update:

- A print job now accepts a `quantity` of at most 10,000, and at most 256 MiB of label copies. If you send more, split the run into several jobs.
- In ERPNext, saving an Item now prints a new label when the save changes a value on the label. If you do not want that, set `"enabled": false` in the `Item` rule before you update.
- On Odoo 20.0 there is no Barcode addon yet. The core, Delivery, and Manufacturing addons are available.

### Added

- **Odoo 20.0 (`scripts/package-odoo-addons.py`, `scripts/test-odoo-e2e.sh`)**: The core, Delivery, and Manufacturing addons now work on Odoo 20.0. Continuous integration installs them there and prints from them, next to 18.0 and 19.0. The same test was run by hand on 16.0 and 17.0 for this release. The field mapper with its preview and the weigh-and-label panel work there too, on OWL 3 (`#380`, `#381`).
- **Odoo 20.0 printers next to Zetik (`addons/odoo_zetik_print_delivery/models/stock_picking.py`)**: Odoo 20.0 has its own printer module. If an ePOS printer is linked to the delivery slip and the operation type prints that slip on validation, Odoo sends the slip to the ePOS printer and Zetik prints the labels, each once. If the linked printer is a ZPL printer, Odoo downloads the slip as a PDF instead. The same goes for the slip that the Print Zetik Labels button adds. We tested this with simulated printers (`#381`).
- **Odoo 20.0 in the release (`scripts/erp_store_assets.py`)**: The release files contain the core, Delivery, and Manufacturing addons for Odoo 20.0, and the public Odoo repository gets a 20.0 branch. The Barcode addon stops at Odoo 19.0 (`#382`).
- **Store page for Odoo 20.0 (`addons/odoo_zetik_print/store/index-20.0.html`)**: The core addon has its own page on that version. It presents the job status and history, the routing rules, the field mapping with a preview, the controlled reprints, and the printers that do not speak ZPL. We checked each point on Odoo 20.0, with a simulated printer (`#382`).
- **Setup script for the first printer (`packaging/scripts/zetik-edge-setup.sh`)**: Every Zetik Edge package and archive now contains `zetik-edge-setup` and the 100 x 150 mm parcel label. Give the script the printer's IPv4 address and an `admin` key. It checks that the printer answers, then creates the printer, its pool, and the approved template, and says what to do next in Odoo. You can run it again after a failure: it keeps what already exists. It needs `curl` and `jq` (`#377`).
- **Printer simulator in the release (`scripts/package-musl-tarballs.sh`)**: Each release now contains `zetik-printer-sim` for `x86_64` and `aarch64` Linux, so you can try Zetik without a thermal printer and without compiling anything. `SHA512SUMS` and the signed release manifest cover both archives (`#378`).
- **Message after the first print in Odoo (`addons/odoo_zetik_print/models/first_print.py`)**: When the first job of a database is completed, the user who started it sees one message with a button to our GitHub Discussion and the address `oss@zetik.io`. A database that already has a completed job does not show it. The message sends nothing, and the store page describes it (`#379`).

### Changed

- **One list of Odoo versions (`scripts/erp_store_assets.py`)**: `ODOO_MODULES_BY_MAJOR` says which addons exist for which Odoo version. The packager, the store assets, the export to the public repository, the version check, and the tests read it. To release without a version, remove its line (`#382`).
- **Odoo addon names**: In the Odoo Apps list, the addons are now called "Thermal Label Printing", "Thermal Labels: Barcode", "Thermal Labels: Delivery", and "Thermal Labels: MRP". The technical names stay the same, so an installed addon updates in place. The packager refuses a name longer than 25 characters or with the company name in it (`#376`).
- **Odoo store pages (`addons/odoo_zetik_print*/static/description/index.html`)**: Each page now starts with the two problems the addon solves, then lists the requirements and gives the documentation address. The requirements name the Linux machine for Zetik Edge, the network printer, and the hosting: Odoo.sh or your own server, not Odoo Online. The pages now name ZPL II as the only printer language, because the print status has not been tested on a TSPL2, SBPL, or DPL printer. The addons still offer those formats (`#376`).
- **Odoo addon versions**: The four addons move to `1.1.0`, after the Odoo version: `18.0.1.1.0` on Odoo 18.0, for example.
- **ERPNext addon version**: The addon moves to `1.0.1`. Dolibarr stays at `2.0.0`.
- **Workspace and SBOM versions**: The Rust workspace, the ten package manifests, the Docker Compose files, and the CycloneDX SBOM move to `1.4.0`.

### Fixed

- **Web interfaces in the release files (`scripts/package-musl-tarballs.sh`, `scripts/export-community.py`, `.github/workflows/release-enterprise.yml`)**: The `zetik-edge`, `zetik-edge-enterprise`, `zetik-hub`, and `zetik-portal` files of a release were compiled without their web interface, and showed a placeholder page in its place. The archives, the `.deb` and `.rpm` packages, the container images, and the appliance images were all affected. The release now builds the interfaces first and stops if one is missing. On `x86_64` it also starts the installed edge daemon, and fails if the dashboard or the station shows the placeholder (`#428`).
- **Automatic Item labels in ERPNext (`addons/erpnext_zetik_print/erpnext_zetik_print/events.py`)**: After its first automatic print, an Item with a changed label got a conflict error and no new label. A save now prints a new label when it changes a value on the label, and does nothing otherwise. Saving a template with variants can print one label for each variant. To turn automatic Item labels off, set `"enabled": false` in the `Item` rule (`#413`).
- **Print Label in ERPNext after a failed print (`addons/erpnext_zetik_print/erpnext_zetik_print/api.py`)**: After a failed print, the button said the label was already printed and nothing came out. Each click now prints a new label. A failed job is reported as an error, and a paused or running job as not printed yet. When Zetik Edge fails during a print or its answer is lost, the message asks you to check the printer before you print again (`#412`).
- **Package labels for a Zetik Operator without Inventory rights (`addons/odoo_zetik_print/models/stock_quant_package.py`)**: Odoo refused the print, because the user could not write the SSCC on the package. The Zetik Operator group is now enough. The addon itself writes the SSCC, and the package name if the print rule asks for it. The user must be able to read the package, and still cannot edit it (`#393`).
- **Package labels for a user without an email address (`addons/odoo_zetik_print/models/chatter_note.py`)**: On Odoo 18.0 and earlier, the print stopped with `Unable to send message, please configure the sender's email address.` The label now prints and the note in the Chatter still names the user. The addon adds that note only to a record that the user can read (`#392`).
- **A Chatter note that Odoo refuses no longer cancels a print (`addons/odoo_zetik_print/models/chatter_note.py`, `addons/odoo_zetik_print_mrp/models/mrp_workorder.py`)**: The label was already out, but Odoo dropped the print job and the SSCC with the note. Both now stay, and the error goes to the Odoo log (`#392`).
- **Transfers for users without a Zetik group (`addons/odoo_zetik_print/models/stock_picking.py`, `addons/odoo_zetik_print/models/stock_quant_package.py`)**: With the core addon installed, an Inventory user who was not a Zetik Operator could neither validate a transfer nor put it in a pack. Odoo refused with `You are not allowed to access 'Zetik No-Code Label Mapping Rule' (zetik.print.rule) records.` Both now work, and no label is printed. Automatic labels still need the Zetik Operator group.
- **Failed prints from the package button and the reprint window (`addons/odoo_zetik_print/models/stock_quant_package.py`, `addons/odoo_zetik_print/models/zetik_reprint_wizard.py`)**: Odoo showed the error but dropped the job, its note, and the SSCC of a label that could be out already. With several print rules, it also dropped the jobs that had printed. All of them now stay, and the user sees the reason of each failure. If the cloud relay fails after the package has its SSCC, the browser prints over the LAN, as it does for a transfer. A mapping that reads a text as a number now gives a reason too, instead of a server error. If Zetik Edge cannot be reached to give a new package its SSCC, Odoo still shows an error and keeps no job (`#405`).
- **Retry of a controlled reprint (`addons/odoo_zetik_print/models/zetik_print_job.py`)**: The Zetik Edge ledger now records the reason, the note, and the supervisor of the first attempt, even if another user clicks Retry or if the browser prints over the LAN (`#405`).
- **Retry of a job that Zetik Edge already has (`addons/odoo_zetik_print/core/print_response.py`)**: If the printer had failed, Retry printed nothing, but Odoo showed the job as Deduplicated with a green note and a label count. The job now stays Failed with its first error, and Odoo tells the operator to check whether a label came out, then to print again from the document. A job that is paused or still in progress in Zetik Edge has its own message. The same goes for a first print, a controlled reprint, a print over the LAN, and the Barcode and work order screens (`#404`).

### Security

- **Print quantity limit (`crates/zetik-edge/src/print_pipeline.rs`)**: A print job now accepts a `quantity` of at most 10,000, and at most 256 MiB of label copies in memory. Above that, Zetik Edge refuses the job before it prints anything (HTTP `400` on the REST API). Before, one authenticated request with a very large `quantity` could use all the memory of the machine. The limit also applies to MQTT, watched folders, print stations, and the ERP connectors. It does not apply to `POST /api/v1/print/batch`, which takes one item for each label.
- **Long input no longer freezes a page (`packages/ui/src/lib/trim-chars.ts`, `apps/web-portal/src/checker/input-parser.ts`)**: A scan with a very long run of line breaks, a URL with a very long run of slashes, or an unclosed quoted string in the GS1 checker could block the browser tab for minutes. The time now grows in proportion to the length of the text.

### Known limits

- The Odoo addons were tested with simulated printers, and the Barcode addon was not run, because it needs Odoo Enterprise. The update from 18.0 to 19.0 has still not been tried on a real database converted by Odoo's upgrade service. Make a backup and try the update on a copy first.
- The parcel label cannot be printed when the postal code contains a space, as in `SW1A 1AA` (`#431`).
- When Zetik Edge refuses a print, Odoo and Dolibarr show `HTTP 400: bad_request` without the reason (`#429`). An automatic print in Odoo with a wrong field path prints nothing, and only the Odoo log says so (`#430`).
- On Odoo 20.0, weigh-and-label without a typed lot prints a label with an empty lot, and Odoo generates the lot later, when the order is closed. Type the lot before you print (`#398`).
- In weigh-and-label, the Manual Weight field of the work order form is read in the unit of the order and does not say so. Quantities in pounds can print with too many digits. From 19.0 on, a rule that maps `lot_producing_id` or `finished_lot_id` prints nothing: map `lot_name` instead (`#394`).
- In ERPNext, a document whose name contains a space, a colon, or a character outside ASCII, such as an accent, cannot be printed (`#414`).
- Register a printer in Zetik Edge by its IP address. If a direct API call registers it by host name, Zetik Edge refuses the printer but keeps it, and does not start again (`#406`).
- Zetik Edge sends the Zebra status command `~HS` to TSPL2, SBPL, and DPL printers too. One that does not answer it could print a label twice, or print it and report a failure. This comes from reading the code and has not been tested on such a printer (`#402`).
- Zetik Hub and Zetik Portal images that you build from source with Docker Compose show a placeholder page instead of the web interface. The release images are not affected (`#433`).

## [1.3.3] - 2026-12-26

This release repairs the Odoo addons. In 1.3.2 they could not be installed on Odoo 19.0, and two of their screens did not open on Odoo 16.0. The print engine, Zetik Edge, Zetik Hub, and the label formats are the same as in 1.3.2.

Before you update:

- The Delivery addon now depends on Odoo's `stock_delivery` module from 17.0 on. Odoo installs it during the update if it is missing, so it must be available on your server. On 16.0 the addon still depends on `delivery`.
- When you move a database from 18.0 to 19.0, a mapping that reads `package_use` on a package must be changed by hand to `package_type_id.package_use`. Odoo 19 moved that field to the package type.

### Added

- **Packages on Odoo 19.0 (`addons/odoo_zetik_print/models/stock_move_line.py`, `addons/odoo_zetik_print/models/stock_quant_package.py`)**: Put in Pack prints one label per new package, from the transfer, from the Moves view, with a carrier, and for a package that holds other packages. A package that already has a label does not get a second one when you add products to it (`#372`).
- **Package rules and past jobs move from 18.0 to 19.0 (`addons/odoo_zetik_print/migrations/19.0.1.0.1/pre-move-to-stock-package.py`)**: Odoo 19 replaced the package model, and an update without this script deletes the print rules that point to the old one. The script keeps the rules and the print jobs. It does not change saved filters on print jobs that name the old model (`#372`).
- **Version check for the ERP addons (`scripts/check-erp-module-versions.py`)**: Continuous integration now fails when an Odoo, ERPNext, or Dolibarr addon differs from the last release and kept its version number. Odoo offers an update only when that number goes up (`#374`).
- **Test with a real Odoo (`scripts/test-odoo-e2e.sh`)**: The script installs the core, Delivery, and Manufacturing addons as they are published, prints to a printer simulator, and opens their screens in a browser. It accepts Odoo 16.0 to 19.0. Continuous integration runs it on 18.0 and 19.0, and it was run by hand on 16.0 and 17.0 for this release. The Barcode addon is not in this test, because it needs Odoo Enterprise (`#364`, `#374`).
- **Help for blurry Odoo labels (`apps/docs/src/content/docs/connect-your-erp-or-machines/blurry-odoo-labels.mdx`)**: A new page, in English and French, explains why labels printed from Odoo can come out blurry and how to fix them (PR `#388`).

### Changed

- **Odoo addon versions**: The core, Barcode, Delivery, and Manufacturing addons move to `1.0.1`, after the Odoo version: `18.0.1.0.1` on Odoo 18.0, for example. ERPNext stays at `1.0.0` and Dolibarr at `2.0.0`.
- **Workspace and SBOM versions**: The Rust workspace, the ten package manifests, the Docker Compose files, and the CycloneDX SBOM move to `1.3.3`.
- **A4 delivery slip texts (`addons/odoo_zetik_print_delivery`)**: The option on a print rule adds Odoo's A4 slip to the Print Zetik Labels button only, and never to the validation of a transfer. Its label, its help, and the store pages said otherwise and are corrected. From 17.0 on they point to the Delivery Slip option in the Hardware tab of the Odoo operation type, which prints the slip on validation. Odoo 16.0 has no such option (`#371`).
- **Odoo and Edge API documentation (`apps/docs/src/content/docs/connect-your-erp-or-machines/odoo.mdx`, `apps/docs/src/content/docs/reference/edge-rest-api.mdx`)**: The Odoo guide links the published addons and explains how an Odoo on another machine reaches Zetik Edge, which printers to use, and how the A4 slip is printed. Both pages explain how to create and approve a label template (PR `#389`).
- **Pinned Rust version (`rust-toolchain.toml`)**: Builds use Rust 1.101.0 instead of the latest stable release, so a new Rust release no longer changes the result of a build (PR `#361`).

### Fixed

- **Installation on Odoo 19.0 (`addons/odoo_zetik_print`, `scripts/package-odoo-addons.py`)**: The addons stopped at installation with `Model 'stock.quant.package' does not exist in registry`. They now install, pair with Zetik Edge, and print a label when a delivery is validated. The Zetik groups appear in the user form, and the unique constraints apply (`#370`).
- **Weigh-and-label on Odoo 19.0 (`addons/odoo_zetik_print_mrp/models/mrp_workorder.py`)**: A product sold by weight is labeled with its weight. The lot typed by the operator is linked to the manufacturing order. For a product tracked by serial number, the new number is added to the order and the earlier ones stay (`#373`).
- **Weight typed in the weigh-and-label panel (`addons/odoo_zetik_print_mrp/static/src/core/weigh_and_label_logic.js`)**: The panel asks for kilograms, but Odoo read the number in the unit of the work order. A weight of 2.5 typed on an order in grams printed 2.5 g. It is now read in kilograms and prints 2500 g. Orders in kilograms print the same label as before (`#373`).
- **Print rule form and weigh-and-label panel on Odoo 16.0 (`addons/odoo_zetik_print/static/src/core/odoo_version_adapter.js`, `scripts/package-odoo-addons.py`)**: Both failed with `C is not a constructor`, because Odoo 16.0 registers a screen component in another way, and their templates lacked the `owl` mark that Odoo 16.0 asks for. Printer alerts from Zetik Edge did not reach the browser either, with `bus_service.subscribe is not a function`. All three now use what Odoo 16.0 provides (`#374`).
- **Barcode addon on Odoo 16.0 (`scripts/package-odoo-addons.py`)**: Its button had the same missing mark, and it called the original Barcode screen in a way that Odoo 16.0 does not support. Both are corrected from the Odoo 16.0 source code. The result has not been run, because the Barcode app is part of Odoo Enterprise (`#374`).
- **Put in Pack from the Moves view on Odoo 18.0 (`addons/odoo_zetik_print/models/stock_picking.py`)**: The button stopped with a `TypeError` about `move_lines_to_pack`. It now packs the lines and prints the label (`#372`).
- **One label per matching rule for a carrier delivery (`addons/odoo_zetik_print_delivery/models/stock_picking.py`)**: The Delivery addon had a second trigger, on the shipment to the carrier, next to the one on validation. On 18.0 and 19.0 it never ran. On 16.0, reading the code shows that it could print each label twice. It is removed, and a validated delivery prints one label per matching rule on 16.0 to 19.0 (`#371`).
- **Publication of the ERP addon sources (`.github/workflows/release-erp-mirrors.yml`)**: The workflow failed for 1.3.1 on a runner that still held the files of the previous release. It now works in a new folder each time (PR `#360`).

### Known limits

- The update from 18.0 to 19.0 was tested by replaying its steps on a 19.0 database. A real 18.0 database converted by Odoo's upgrade service has not been tested. Make a backup and try the update on a copy first.
- Printing a package is refused to a Zetik Operator who has no Inventory group on 18.0 and 19.0 (`#393`), and to a user without an email address on 18.0 (`#392`).
- In weigh-and-label, the Manual Weight field of the work order form is read in the unit of the order and does not say so. Quantities in pounds can print with too many digits. On 19.0, a rule that maps `lot_producing_id` or `finished_lot_id` prints nothing: map `lot_name` instead (`#394`).

## [1.3.2] - 2026-12-24

This release makes the ERPNext addon meet two Frappe Cloud packaging rules. The print engine, Zetik Edge, Zetik Hub, and the label formats are the same as in 1.3.1.

### Changed

- **Workspace and SBOM versions**: The Rust workspace, the ten package manifests, the Docker Compose files, and the CycloneDX SBOM move to `1.3.2`. The ERP addons keep their own versions: Odoo `18.0.1.0.0`, ERPNext `1.0.0`, and Dolibarr `2.0.0`.

### Fixed

- **ERPNext addon on Frappe Cloud (`addons/erpnext_zetik_print`)**: Frappe Cloud only accepts an app that has a `patches.txt` file next to `hooks.py` and a version range with an upper bound. The addon had neither. It now ships `patches.txt`, with no patch in it, and declares Frappe and ERPNext `>=14.0.0,<17.0.0`. Both rules come from the Frappe Cloud source code. Its version check, run locally, refuses the old range and accepts the new one. The app had not been submitted when this entry was written. The fix reaches the public repository when this version is tagged (`#331`, PR `#358`).

## [1.3.1] - 2026-12-24

This release gives the public ERPNext repository its own checks, adds privacy and terms pages to the website, and fixes the workflow that publishes the Linux package repository. The print engine, Zetik Edge, Zetik Hub, and the label formats are the same as in 1.3.0.

### Added

- **Checks in the public ERPNext repository (`addons/erpnext_zetik_print/.github/workflows/ci.yml`)**: The addon now ships its own GitHub Actions workflow, so the public repository can test itself. It runs the unit tests on Python 3.10, 3.12, and 3.14, the JavaScript tests, `ruff`, and Semgrep with the Frappe rules. The workflow reaches the public repository when this version is tagged, and it had not run there when this entry was written (`#331`, PR `#355`).
- **Privacy and terms pages (`apps/web-portal/src/pages/LegalPages.tsx`, `apps/web-portal/src/legal/legal-content.ts`)**: The website has a privacy policy at `/privacy` and terms of service at `/terms`, in English and French, linked from the footer (PR `#355`).
- **Print dialog screenshot for the Dolibarr store pages (`addons/dolibarr_zetik_print/store`)**: The English and French listings now show the Print Zetik Label window (PR `#354`).

### Changed

- **ERPNext 16 support (`addons/erpnext_zetik_print/pyproject.toml`)**: The addon now declares support for version 16, after a check on Frappe 16.68.0 and ERPNext 16.64.0 (PR `#355`).
- **Workspace and SBOM versions**: The Rust workspace, the ten package manifests, the Docker Compose files, and the CycloneDX SBOM move to `1.3.1`. The ERP addons keep their own versions: Odoo `18.0.1.0.0`, ERPNext `1.0.0`, and Dolibarr `2.0.0`.

### Fixed

- **Package repository sync (`scripts/sync-community-r2.sh`, `.github/workflows/sync-community-r2.yml`)**: The workflow stopped on the v1.3.0 tag with "missing required tool: gh" before uploading anything. It now installs pinned versions of `gh` and `aws` and checks their SHA-256 sums first (PR `#352`).

## [1.3.0] - 2026-12-22

The GS1 Checker can now read a barcode from a picture. The TCO simulator covers fleets that rent extra printers for a season, and the ERP addons get real store pages and corrected documentation. The rest of the release is build and publishing work. Limits that are known today are stated in each entry.

### Added

- **Barcode reading from an image in the GS1 Checker (`apps/web-portal/src/pages/CheckerPage.tsx`, `apps/web-portal/src/checker/ImagePanel.tsx`, `packages/wasm-client/src/decode.ts`)**: The new `Image` tab on `/checker` takes a PNG, JPEG, or WebP file by upload, drop, or paste, reads the barcode, and runs the GS1 audit on its content. Decoding runs in a worker inside the browser, so the image never leaves the computer. The decoder is downloaded only when the first valid image arrives, and the page says so when that download fails. The PDF report of an image audit states what a picture cannot prove. Files are limited to 10 MiB and 64 million pixels, and the longest side is scaled down to 4096 pixels. Real photos, skewed or blurred images, Firefox, Safari, and phones have not been tested. An EAN-13 that starts with 0 is shown as UPC-A, and a QR code in FNC1 mode as a plain QR code. A valid retail code such as an EAN-13 still gets a "Non-Compliant" badge, because the page audits against the Sunrise 2027 profile, which expects a GS1 Digital Link (`#329`).
- **Label decoder module (`crates/zetik-decode-wasm`)**: A new Community crate built on `qrcode-ai-rxing` `0.10.1` reads GS1-128, Code 128, GS1 and plain Data Matrix, QR, EAN-13, EAN-8, UPC-A, UPC-E, and ITF. Tests cover rendered labels turned by 0, 90, 180, and 270 degrees, and no other angle. Building the workspace now needs Rust 1.95 instead of 1.88 (`#327`).
- **Seasonal fleets in the TCO simulator (`apps/web-portal/src/pages/TcoPage.tsx`, `apps/web-portal/src/tco/tco-methodology.ts`, `apps/web-portal/src/tco/tco-share-url.ts`)**: A logistics preset adds printers that are only needed for some months of the year, and shared links carry the two new inputs. Links made with v1.2.0 give the same result as before. A dated methodology on the page and in the PDF lists every assumption. The prices are editable assumptions, not quotes from a public price list (`#323`).
- **XCP-ng import guide (`apps/docs/src/content/docs/install/zetik-os-appliance.mdx`)**: The appliance page explains, in English and French, how to import the `.ova` with Xen Orchestra or `xe`. Neither route has been run on a real XCP-ng host (`#323`).
- **Store pages for the ERP addons (`addons/odoo_zetik_print`, `addons/erpnext_zetik_print`, `addons/dolibarr_zetik_print`, `packaging/erp-stores/SUBMISSION.md`)**: Each addon now has an icon, a banner, screenshots of the running software, and an English and French listing. The Odoo screenshots come from Odoo 18 only, also in the archives for 16, 17, and 19, and the image of the Barcode addon shows Zetik Edge. No addon has been submitted to a store (`#326`).
- **Public source repositories for the Odoo and ERPNext addons (`scripts/export-erp-mirrors.py`, `.github/workflows/release-erp-mirrors.yml`)**: A release tag can now publish the addon sources to `zetik-hq/odoo-zetik-print` (branches `16.0` to `19.0`) and `zetik-hq/erpnext_zetik_print`. The two repositories did not exist when this entry was written, and nothing had been pushed. The documentation describes how each addon is installed today (`#328`).
- **Package repository sync (`scripts/sync-community-r2.sh`, `.github/workflows/sync-community-r2.yml`)**: A release tag can now publish the signed `apt` and `yum` repository. The script checks the build attestation, refuses to go back to an older version, and uploads packages before the indexes that name them. It has only run against a local test server. When this entry was written, `packages.zetik.io` still served 1.1.0 (`#325`).

### Changed

- **Release builds reuse compiled binaries (`.github/workflows/release-enterprise.yml`, `.github/workflows/appliance-images.yml`, `scripts/stage-prebuilt-oci.sh`)**: Container and appliance jobs take the binaries of the musl job instead of compiling them again, and pull requests build the x86_64 appliance only. Total runner time without publishing was 92 min 00 s in run `50787735325` and 42 min 26 s in run `50911594056`. That is one run on each side, on different commits, so it is an indication and not a benchmark. The appliance workflow has not been timed since the change (`#324`).
- **ERPNext and Dolibarr archives named after the addon version (`scripts/package-erpnext-addon.py`, `scripts/package-dolibarr-addon.py`)**: The files are now `erpnext_zetik_print-1.0.0.tar.gz` and `module_zetikprint-2.0.0.zip`, the name Dolistore requires. They used to be `erpnext_zetik_print-1.2.0.tar.gz` and `dolibarr_zetik_print-1.2.0.zip`, with the Zetik version. Update any script that downloads them by name (`#326`, `#333`).
- **Documentation goes live with the sealed release (`.github/workflows/deploy-docs.yml`)**: A push to `main` publishes `docs.zetik.io` only when the sealed release manifest has the same version as the docs, so install commands never name files that cannot be downloaded yet (`#330`).
- **Guided Cold Root ceremony (`scripts/cold-root-ceremony.sh`)**: One script now walks the maintainer through the offline signing of a release (PR `#319`).
- **Release checks follow the workspace (`scripts/tests/test_ga_docs_and_v1_prep.py`)**: The documentation tests read versions, crates, and apps from the workspace manifests instead of fixed lists (`#322`).
- **Workspace & SBOM Version Alignment (`Cargo.toml`, `Cargo.lock`, `package.json`, `docker/compose`, `crates/enterprise/zetik-compliance/sbom/zetik.cdx.json`)**: Moved the Rust workspace, the ten frontend package manifests, the compose examples, the current-release documentation, and the embedded CycloneDX 1.6 SBOM to `1.3.0`. The External ERP Addons keep their own versions: `18.0.1.0.0` for Odoo, `1.0.0` for ERPNext, `2.0.0` for Dolibarr (`#330`).

### Fixed

- **Edge HA failover margin (`crates/enterprise/zetik-edge-ha/src/config.rs`)**: The default maximum election timeout is now 200 ms instead of 250 ms. The old value could use up the whole 500 ms failover limit before an election even started. In 100 test runs under CPU load, the slowest failover went from 496 ms to 403 ms. The shorter timeout is less tolerant of an unstable network: at 40 ms round trip with high jitter, the leader lost its lease 356 times in our test, against once before. A configuration with equal minimum and maximum election timeouts is now rejected at validation (`#338`).
- **Dolibarr module activation (`addons/dolibarr_zetik_print/core/modules/modZetikPrint.class.php`)**: Enabling the module no longer stops with a PHP fatal error (`#326`).
- **Printing from Dolibarr documents (`addons/dolibarr_zetik_print`, `scripts/test-dolibarr-e2e.sh`)**: The print button and the automatic printing never worked on a standard Dolibarr installation, because Dolibarr looked for them in a directory the archive did not create. Both now work, and a test checks them on Dolibarr 18 and 20 with a real Zetik Edge. When a label cannot be printed, Dolibarr shows a warning and still validates the document. The module now installs in `htdocs/custom/zetikprint`. To upgrade, disable the module, delete `htdocs/custom/dolibarr_zetik_print`, install version `2.0.0`, then check the connection mode, the default format, and the TLS verification on the setup page, because Dolibarr resets these three settings (`#333`).
- **Dolibarr module number (`addons/dolibarr_zetik_print/core/modules/modZetikPrint.class.php`)**: The module now uses `491790`, from a range reserved for Zetik on the Dolibarr wiki, instead of `500420`, which cannot be reserved (`#331`).
- **Dolibarr setup page with per-call token renewal (`addons/dolibarr_zetik_print/admin/setup.php`)**: Pairing, saving, and testing the connection now work when `MAIN_SECURITY_CSRF_TOKEN_RENEWAL_ON_EACH_CALL` is on. The page used to refuse all three. It still refuses a forged or missing token (`#334`).
- **Odoo printer pool status (`addons/odoo_zetik_print/core/pool_health.py`)**: Odoo no longer shows every synced printer pool as `Offline`. A pool is now `Ready` when all its printers are online, `Degraded (Failover)` when some are faulted, `Offline` when all are, and `Unknown` when Zetik Edge reports no printer or a state the addon does not know. The printhead wear alert is also read from the right field during a sync (`#335`).
- **Odoo addon license label (`crates/zetik-os/src/release.rs`, `apps/web-portal/src/downloads/i18n.ts`, `README.md`)**: New release manifests, the Download Center, and the README give the Odoo addons their real license, LGPL-3, instead of GPL-3.0-or-later (`#330`).
- **Typed EAN and UPC numbers in the GS1 Checker (`apps/web-portal/src/checker/input-parser.ts`)**: A typed number of 8, 12, or 13 digits is now read as a GTIN and audited as AI (01), so a wrong check digit is reported and a valid number passes. The page and the PDF report say which reading was used (`#340`).
- **French accents in the GS1 Checker PDF (`apps/web-portal/src/checker/pdf-report.ts`)**: The French audit report is now written with its accents.
- **Portal and documentation polish (`apps/web-portal`, `apps/studio`, `apps/docs`)**: Added the missing favicons, listed `.vhdx` in the downloads text, and corrected French accents (PR `#318`, PR `#319`).
- **Community mirror export (`scripts/export-community.py`)**: The public source tree now contains the end-to-end test helpers it needs (PR `#316`, PR `#320`).

### Security

- **Wider leakage check on published archives (`scripts/check-community-leakage.py`)**: The check now opens ZIP archives, up to a fixed size, and refuses an archive inside an archive. It also refuses private keys, `.env` files, agent configuration, and private issue references in the addon sources (`#326`, `#325`).
- **Separate token for the ERP repositories (`.github/workflows/release-erp-mirrors.yml`)**: The addon sync uses its own `ERP_MIRROR_TOKEN`, reads it only on a release tag, and refuses prerelease tags (`#325`).
- **Release builds isolated from pull request jobs (`scripts/isolate-release-home.sh`, `.github/workflows/release-enterprise.yml`, `.github/workflows/release-community-mirror.yml`, `scripts/check-workflow-guards.py`)**: Release jobs now start from an empty Cargo and Rust home. They used to share `~/.cargo` with pull request jobs on the same runners, so a pull request could have changed code that a release then built and signed. Both kinds of jobs still run as the same user, so Docker and the Node tool cache remain shared (`#337`).
- **Patched `domutils` in the documentation build tools (`package.json`, `pnpm-lock.yaml`, `crates/enterprise/zetik-compliance/sbom/zetik.cdx.json`)**: `css-select` is now pinned to `7.0.0`, which brings in `domutils` `4.1.2` and closes six denial-of-service advisories, two of them high. Zetik was not exposed: the package comes with Astro's optional SVG optimizer, which `apps/docs` does not turn on (PR `#350`).

## [1.2.0] - 2026-12-20

Phase 0 feature and hygiene release adding public Cloudflare Workers deployments (`zetik.io`, `studio.zetik.io`, `docs.zetik.io`), the industrial graphite WCAG 2.2 AA redesign, Studio `?template=<id>` deep links, a deterministic offline documentation archive (`zetik-docs-1.2.0.tar.gz`), Hyper-V Gen2 dynamic `.vhdx` appliance images, and neutral shareable TCO simulator URLs.

### Added

- **Public Cloudflare Workers Static Deployments (`apps/web-portal`, `apps/studio`, `scripts/smoke-test-cloudflare.py`, `scripts/check-cloudflare-bundles.py`, `scripts/check-python-bounded-input.py`)**: Published `zetik.io` and `studio.zetik.io` on Cloudflare Workers Static Assets with SEO prerendering, strict CSP/COOP/HSTS headers, `/releases/*` edge redirects, bundle hygiene verification, and bounded-input Python AST guards (Spec `#257`, PR `#271`, PR `#273`, PR `#274`).
- **Bilingual EN/FR Diátaxis Documentation Portal (`apps/docs`, `e2e/docs.spec.ts`)**: Launched `docs.zetik.io` on Astro Starlight with English and French locales, local Inter and JetBrains Mono fonts, offline Pagefind search, deterministic `docs/` ADR/ops/migrate sync, and strict air-gapped Playwright verification (Spec `#262`, PR `#275`, PR `#276`, PR `#277`).
- **Industrial Graphite Redesign & WCAG 2.2 AA Overhaul (`packages/ui`, `packages/compliance-ui`, `apps/web-portal`, `apps/studio`, `apps/docs`, `apps/station`, `apps/edge-ui`, `apps/hub-ui`, `apps/portal-ui`, `e2e/a11y-helper.ts`)**: Rolled out the matte industrial graphite dark default and warm technical-paper light mode, shared `<ZetikLogo />` mark, CSS-only motion gated by `prefers-reduced-motion: reduce`, redesigned Studio IDE chrome, and zero-dependency Playwright WCAG 2.2 AA checks (Spec `#278`, PR `#286`).
- **Studio `?template=<id>` Deep Links (`apps/studio`)**: Added strictly client-side resolution of `?template=<id>` against the 25 bundled `templates-catalog/manifest.json` entries with `#ir=` taking precedence, non-blocking EN/FR fallback notices for unknown or malformed IDs, and zero runtime network requests (`#290`).
- **Docs Template Deep-Link Mapping (`apps/docs/scripts/template-catalog.mjs`, `apps/docs/src/content.config.ts`, `apps/docs/src/components/overrides/TableOfContents.astro`)**: Added optional frontmatter `templateId` validation against `templates-catalog/manifest.json`, emitting `https://studio.zetik.io/?template=<id>` links across five EN/FR tutorial and guide pages with `verify-dist` and Playwright enforcement (`#293`).
- **Deterministic Offline Documentation Archive (`scripts/package-docs-archive.py`, `crates/zetik-os/src/release.rs`, `apps/docs/src/components/OfflineDocsLink.astro`, `apps/web-portal/src/pages/DownloadsPage.tsx`)**: Added reproducible `zetik-docs-<version>.tar.gz` packaging (EN/FR HTML, offline Pagefind index, and local fonts without Cloudflare metadata or sourcemaps), Community release workflow integration, `documentation` release manifest classification (`zetik-docs-offline`), home/footer archive links on `apps/docs`, Cloudflare bundle archive bans, and conditional `/downloads` rendering with dynamic NIS2 section numbering (`#294`).
- **Hyper-V Gen2 Dynamic `.vhdx` Appliance Images (`os/scripts/package.sh`, `os/scripts/check-artifacts.sh`, `crates/zetik-os/src/release.rs`, `.github/workflows/appliance-images.yml`)**: Added dynamic `.vhdx` disk image generation via `qemu-img`, `qemu-img info`/`check` validation gates, edition-isolated Community/Enterprise release manifest classification, and EN/FR Hyper-V Gen2 documentation noting that live Windows Hyper-V boot is not measured in CI (`#292`).
- **Neutral Shareable TCO Simulator URL (`apps/web-portal/src/tco/tco-share-url.ts`, `apps/web-portal/src/components/CopyButton.tsx`, `apps/web-portal/src/pages/TcoPage.tsx`)**: Serialized 11 bounded numeric and boolean 36-month TCO inputs into neutral query parameters (zero competitor trademarks) with safe clamping, `replaceState` history sync, and a reusable copy-link button (`#291`).

### Changed

- **Retrospective CI & Verification Guardrails (`scripts/verify.sh`, `e2e/`)**: Fixed E2E timing races, hardened accessibility/UI/documentation guards, and expanded `verify.sh --scoped` coverage (PR `#287`).
- **Pricing Download Version Parity (`apps/web-portal/src/pricing/pricing-data.ts`, `apps/web-portal/src/pages/PricingPage.tsx`)**: Parameterized the `/pricing` bottom download card copy with `RELEASE_MANIFEST.releaseVersion` so it stays aligned with the sealed manifest shown on `/downloads`.
- **Fail-Closed `.vhdx` & Offline Docs Archive Leakage Scanning (`scripts/check-community-leakage.py`)**: Extended the ADR-0019 Community export zero-leakage gate to scan `.vhdx` appliance filenames and enforce narrow fail-closed validation on `zetik-docs-<version>.tar.gz` archives (`#292`, `#294`).
- **Workspace & SBOM Version Alignment**: Bumped the Rust workspace, lockfile, all ten workspace frontend applications and shared TypeScript packages, current-release documentation examples, and the embedded CycloneDX 1.6 SBOM to `1.2.0` while keeping unchanged External ERP Addons (Odoo, ERPNext, Dolibarr) at `1.0.0` (`#295`).

### Security

- **`css-what` Build-Time Override (`package.json`, `pnpm-lock.yaml`, `crates/enterprise/zetik-compliance/sbom/zetik.cdx.json`)**: Pinned `css-what` to `8.1.0` via `pnpm.overrides` to remediate three medium-severity build-time advisories (`GHSA-9j36-46c5-8qff`, `GHSA-2xp8-p559-r942`, `GHSA-4x64-245j-54h4`) transitively pulled by `svgo` and `css-select` in `apps/docs` (`#289`).

## [1.1.0] - 2026-12-18

Post-MVP feature release adding Modbus TCP server mode in the OT Bridge, reproducible native Debian and RPM packages, GPG-signed `apt`/`yum` repositories, and CI workflow secret-cleanup guardrails.

### Added

- **Modbus TCP Server Mode (`crates/enterprise/zetik-ot`, `crates/enterprise/zetik-edge-enterprise`, `crates/zetik-edge`, `crates/enterprise/zetik-hub`, `apps/edge-ui`, `apps/hub-ui`)**: Wired Modbus TCP server mode into the OT Bridge with leader-gated Raft HA lifecycle management, persistent SQLite configuration, IPv4/IPv6 bind-address validation, and Edge/Hub supervision UI support (Spec `#243`).
- **Native Community & Enterprise `.deb`/`.rpm` Packages (`packaging/`, `scripts/package-deb-rpm.sh`, `scripts/ensure-nfpm.sh`, `scripts/smoke-test-deb-rpm.sh`)**: Added reproducible `nFPM` package definitions, hardened `systemd` service units, maintainer lifecycle scripts, mutual `zetik-edge` / `zetik-edge-enterprise` conflict enforcement, and containerized Debian/Rocky install smoke tests (Spec `#243`).
- **GPG-Signed `apt`/`yum` Package Repositories & Offline Enterprise Archive (`scripts/build-pkg-repos.py`, `.github/workflows/release-enterprise.yml`, `scripts/export-community.py`)**: Added deterministic GPG-signed Debian (`InRelease`, `Release.gpg`, `Packages.gz`) and RPM (`repomd.xml`, `repomd.xml.asc`) repository generation, private offline Enterprise repository tarball publishing, and split Community/Enterprise release workflow integration (Spec `#243`).
- **Scoped Local CI & Workflow Secret-Cleanup Guardrails (`scripts/verify.sh`, `scripts/check-workflow-guards.py`)**: Added `verify.sh --scoped` mode for non-code packaging, script, workflow, and documentation diffs, plus automated workflow checks enforcing `EXIT` trap cleanup on temporary directories holding signing keys (PR `#247`).

### Changed

- **Fail-Closed Archive Leakage Scanning (`scripts/check-community-leakage.py`)**: Extended the ADR-0019 Community export zero-leakage gate to inspect packaged `.deb`, `.rpm`, `.gz`, and `.tar.gz` artifacts and fail closed on unreadable or corrupt archives.
- **Workspace & SBOM Version Alignment**: Bumped the Rust workspace, lockfile, all nine workspace frontend applications and shared TypeScript packages, and the embedded CycloneDX 1.6 SBOM to `1.1.0` while keeping unchanged External ERP Addons (Odoo, ERPNext, Dolibarr) at `1.0.0`.

## [1.0.0] - 2026-12-17

First General Availability (GA) release of the Zetik industrial thermal labeling, GS1 Sunrise 2027 / Digital Product Passport (DPP), and post-quantum Air-Gap printing platform.

### Added

#### Milestone 1 — Core Engine, Studio, Edge Daemon & Odoo Connector
- **Post-Quantum Cryptography (`crates/zetik-crypto`)**: Pure-Rust hybrid composite signatures (`Ed25519 + ML-DSA-65/87`, `Ed25519 + SLH-DSA-SHA2-256s`), hybrid KEM (`X25519 + ML-KEM-768/1024` + `AES-256-GCM`), strict domain separation, chained `SHA-512` audit ledger links, and `KMAC256` Base32 Crockford anti-counterfeit tags, cross-compiling cleanly to `wasm32-unknown-unknown`.
- **Integer-Geometry IR & Regulatory Expressions (`crates/zetik-ir`, `crates/zetik-expr`)**: Signed `i64` micrometer `LabelDocument` schema with canonical `BTreeMap` `SHA-512` commit hashes, cycle-free Master Fragment resolution, 1.2 mm EU INCO legal font floor validation, deterministic date arithmetic, and EU INCO 1169/2011 14-allergen highlighting across 6 languages.
- **GS1 Sunrise 2027 & DPP Engine (`crates/zetik-gs1`)**: Full GS1 Application Identifier dictionary, Modulo-10 check digits (GTIN-8/12/13/14, SSCC-18), GS1-128 optimizer, and GS1 Digital Link URI builder/validator with `KMAC256` AI `91` anti-counterfeit tags.
- **Nanometer Rasterizer, Printer Backends & Wasm (`crates/zetik-render`, `crates/zetik-backends`, `crates/zetik-wasm`)**: Integer-nanometer dot-snapping for 203/300/600 dpi, 1-bit monochrome rasterizer with embedded fonts and Atkinson dithering, native transpilers for ZPL II, TSPL2, SBPL, DPL, and vector PDF/A, plus isomorphic browser Wasm bindings.
- **Zetik Studio & Pre-Certified Templates (`apps/studio`, `templates-catalog/`)**: Precision 2D designer with mm rulers, hatched Quiet Zones, instant multi-DPI Wasm preview, real-time GS1 Grade A audit badge, and 25 pre-certified industrial templates.
- **Autonomous Edge Daemon, Spooler & Zero-SSH Support (`crates/zetik-edge`, `crates/zetik-spool`, `crates/zetik-assist`, `relay/zetik-relay`, `apps/edge-ui`)**: SQLite WAL persistence with append-only chained `print_ledger`, sub-second Printer Pool failover, TCP 9100 thermal printer simulator, Watched Folders, MQTT client, and outbound HTTPS 443 PQC WSS/Yamux tele-maintenance with Kill Switch.
- **Official Odoo 16–19 Addon Family (`addons/odoo_zetik_print*`)**: 1-click pairing, stock/barcode/MRP/delivery SSCC workflows, Chatter audit trail, and visual field mapper.

#### Milestone 2 — Shop-Floor Kiosk, UHF Gen2 RFID & Zetik Migrate
- **Zetik Station & Certified Scales (`apps/station`)**: Glove-friendly dark-mode shop-floor touch UI with controlled reprint reasons and Mettler Toledo SICS, Ohaus, Sartorius, and Precia Molen scale drivers (Auto-Print on Stable Weight and Match & Verify).
- **UHF Gen2 RFID Encoding & Dead-Chip Handling (`crates/zetik-gs1`, `crates/zetik-backends`, `crates/zetik-edge`)**: Bit-level EPC Gen2 (`SSCC-96`, `SGTIN-96`, NFC) encoding with Read-After-Write verification, automatic `VOID` overstrike, and gap-free serial re-issue.
- **Zetik Migrate & 100-Label Golden Corpus (`crates/zetik-migrate`)**: Reverse ZPL II / TSPL2 decompiler to clean Zetik IR, passive Shadow Mode, pixel-by-pixel optical equivalence PDF certificates, and CI-verified 100-label golden corpus.

#### Milestone 3 — Multi-Site Governance, 21 CFR Part 11 Compliance, Air-Gap & Zetik OS Appliance
- **Central Control Plane & Raft HA (`crates/enterprise/zetik-hub`, `crates/enterprise/zetik-edge-ha`, `crates/enterprise/zetik-edge-enterprise`, `apps/hub-ui`)**: PostgreSQL 19 + S3 Object Lock WORM storage, bidirectional PQC mTLS 1.3 Hub-to-Edge gRPC sync, central offline Range Leases, Active/Passive Raft HA (< 500 ms failover), and Enterprise SSO (OIDC, SAML 2.0, LDAP/AD).
- **Four-Eyes Quality Governance, GHS/CLP & IQ/OQ (`crates/enterprise/zetik-compliance`, `packages/compliance-ui`)**: Visual revision diff comparator, `DRAFT -> QA_REVIEW -> APPROVED_PROD` workflow with 21 CFR Part 11 composite PQC signatures, GHS/CLP chemistry engine (BS 5609 bicolor), one-click PDF/A IQ/OQ qualification dossiers, sanitary inspection search/export, and signed CycloneDX 1.6 SBOM export.
- **Air-Gap Diagnostics & PQC Licensing (`crates/zetik-assist`, `crates/enterprise/zetik-license`)**: 50 MB Flight Recorder, hybrid-KEM encrypted `.zdiag` export with mandatory geometric PII Scrubber, Cold-Root-signed `.zfix` declarative patches, `.zlic` PQC license verification with 30-day non-blocking grace period, and systematic LT Fountain Code Base45 QR activation.
- **Immutable A/B Zetik OS Appliance (`crates/zetik-os`, `os/`)**: `mkosi` and `systemd-repart` appliance recipes (XCP-ng, KVM/Proxmox, VMware, DIN-rail `x86_64`/`aarch64`), dm-verity A/B root slots with Cold-Root-signed `.zos` updates and 5-second Boot Assessment Window rollback, zero-shell `zetik-tui` console (ADR-0012), encrypted `.zdr` disaster recovery, and Level-3 allowlisted maintenance RPCs.

#### Milestone 4 — Industry 4.0 OT, Enterprise ERP & Self-Service Portals
- **OT PLCs, ISO Vision Cameras & Inline Coders (`crates/enterprise/zetik-ot`)**: Clean-room OPC-UA, Modbus TCP, and MQTT Sparkplug B clients, closed-loop ISO/IEC 15415/15416 vision camera integration (Cognex, Keyence, Sick, Datalogic), and inline CIJ/TIJ/Laser coder drivers (Domino, Markem-Imaje, Videojet).
- **Enterprise ERP Connectors & External Addons (`crates/enterprise/zetik-erp`, `addons/erpnext_zetik_print`, `addons/dolibarr_zetik_print`)**: Certified SAP S/4HANA & ECC (BC-XOM/IDoc), Microsoft Dynamics 365, and Sage X3 connectors plus official `GPL-3.0-or-later` ERPNext and Dolibarr addons.
- **Product-Led Web Portal (`apps/web-portal`)**: 100% static air-gap-safe bilingual EN/FR portal featuring Home Zetik Studio Live, `/checker`, 4-scenario Wasm Playground, 36-month integer euro-cent TCO/ROI simulator, transparent pricing, and static Air-Gap Download Center.
- **Commercial Customer & Integrator Partner Portals (`crates/enterprise/zetik-portal`, `apps/portal-ui`)**: Authenticated B2B portal with `HttpOnly` sessions, CSRF, 5-role RBAC, mandatory TOTP for `ZetikOperator`, EU VIES VAT quotes, Purchase Orders, PSP webhook reconciliation, Factur-X EN 16931 PDF/A-3b invoicing, Mode A/B `.zlic` licensing, `.zdiag`/`.zfix` dropbox, Customer Document Vault, and Self-Service Integrator Partner Portal (NFR licenses, 30-day Trial Claim Tokens, scoped technical delegation, Buy-Resell, and cash-basis commission ledger).

#### Release Readiness & v1.0 Hardening
- **Leader-Gated OT Bridge & Persistent Idempotency**: Wired leader-gated OT Bridge lifecycle into the Enterprise Edge Raft HA runtime and persisted the OT idempotency replay window (`session_epoch`, `trigger_seq`) in Edge SQLite across restarts and leader failovers.
- **Shop-Floor RFID Recovery & Restart Persistence**: Added authorized `PAUSED` RFID job resume API and Station/Edge UI actions resuming from the next unallocated SSCC without gaps, plus SQLite persistence for per-printer `~RV` counter baselines and pending reconciliation decisions.
- **Production Fail-Closed Hardening & CLI TOTP Bootstrap (`crates/zetik-http-guard`)**: Enforced `ZETIK_ENV=production` fail-closed startup guards (PostgreSQL TLS, `Secure` cookies, non-in-memory PSP/email adapters, Cold Root key presence), built-in HTTP rate limiting (`429 Too Many Requests` + `Retry-After`) with trusted-proxy verification, security headers (`HSTS`, `CSP`, `X-Content-Type-Options`, `X-Frame-Options`), and `zetik-hub bootstrap` / `zetik-portal bootstrap` CLI commands with mandatory RFC 6238 TOTP enrollment.
- **Split Open Core Release Pipeline, Dual-Edition Appliances & Packaging**: Added private monorepo / clean-history public Community mirror (`zetik-hq/zetik`, ADR-0019) via `scripts/export-community.py` and `scripts/check-community-leakage.py`, dual-edition (`community`/`enterprise`) Zetik OS Appliance builds, static musl `.tar.zst` tarballs, multi-arch OCI Dockerfiles and production Compose stacks (`docker/`), deterministic ERP addon packagers, offline Cold Root `zetik-image seal-release` / `verify-release` and web portal manifest regeneration, enforced CycloneDX 1.6 SBOM `--check` drift gate, and GitHub SLSA Build Provenance attestations on Community releases.
- **Executable Production Runbooks & GA Security Policy**: Authored production runbooks in `docs/ops/` (Cold Root ceremony, central server deployment, shop-floor Edge HA & Zetik OS Appliance ops, and 21 CFR Part 11 / NIS2 incident response), updated `SECURITY.md` for `v1.x` GA support and offline Cold Root verification, and synchronized root documentation and ADRs `0001`–`0019`.
