<?php
/* Copyright (C) 2026 Zetik Contributors
 *
 * SPDX-License-Identifier: GPL-3.0-or-later
 *
 * Tells the Dolibarr user, and the Dolibarr log, about a label that did not print.
 */

declare(strict_types=1);

require_once __DIR__ . '/ZetikPrintDispatcher.php';

final class ZetikPrintNotice
{
    public static function warn(ZetikPrintOutcome $outcome, string $action, object $object, Translate $langs): void
    {
        $langs->load('zetikprint@zetikprint');

        // Core prints event messages as HTML, and the detail comes from the Edge.
        $detail = htmlspecialchars($outcome->detail, ENT_QUOTES | ENT_SUBSTITUTE, 'UTF-8');
        $unconfirmed = $outcome->status === ZetikPrintStatus::Unconfirmed;
        $message = $unconfirmed ? 'ZetikPrintUnconfirmed' : 'ZetikLabelNotPrinted';
        setEventMessages($langs->transnoentitiesnoconv($message, $detail), null, 'warnings');

        dol_syslog(
            sprintf(
                'ZetikPrint: %s for object %d %s: %s',
                $action,
                ZetikPrintDispatcher::idOf($object),
                $unconfirmed ? 'has no print confirmation' : 'did not print',
                $outcome->detail
            ),
            LOG_WARNING
        );
    }
}
