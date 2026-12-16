---
status: accepted
---

# EAN-13 module floor at 0.249 mm with a 12X quiet zone

An EAN-13 layer validates from a 0.249 mm module (75% magnification), down from
0.264 mm (80%), and its minimum quiet zone goes from 11 to 12 modules. The GS1
General Specifications allow the 75% to 80% range for on-demand thermal and laser
printing only, which is the only printing Zetik drives, on the condition that the
quiet zone stays as wide as at 80%: 11 x 0.264 mm = 2.904 mm, which 12 modules
reach from the new floor (12 x 0.249 mm = 2.988 mm). We lowered the floor because
a 203 dpi head prints the 2-dot module (0.250 mm) that legacy TSPL and ZPL streams
use; under the old floor the snap promoted it to 3 dots (0.375 mm), half as wide
again as the label being migrated.

## Considered Options

- **Keep 0.264 mm.** No stored document changes, but a legacy EAN-13 at 2 dots on
  203 dpi cannot be rebuilt at its size: the import either widens it or falls back
  to an image.
- **11X from 0.264 mm up, 12X below.** Keeps every stored document valid. Rejected
  because the minimum quiet zone would then depend on the module, while every other
  symbology has one constant; the extra module costs at most 0.66 mm per side at
  200%.
- **0.249 mm with a flat 12X** (chosen).

## Consequences

- A stored document with an EAN-13 quiet zone of 11 modules no longer validates
  (`BarcodeQuietZoneTooSmall`), whatever its module. There is no migration: the
  document has to be edited to 12. The bundled `retail-ean13-shelf` template was
  updated.
- At 203 dpi an EAN-13 layer that asks for a module between 0.249 mm and 0.264 mm
  now prints at 2 dots instead of 3. Labels printed from such a document become
  narrower.
- GS1 ties the 75% allowance to the bar height of an 80% symbol as well as to its
  quiet zone. Zetik has no minimum bar height for EAN-13, before or after this
  change, so that condition is left to the author of the label.
- The allowance does not cover symbols printed by a press. If Zetik ever produces
  artwork for conventional printing, the floor for that output must go back to
  0.264 mm.
- Scan quality at 2 dots on 203 dpi was not measured on a device.
