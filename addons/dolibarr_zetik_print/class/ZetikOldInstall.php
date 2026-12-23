<?php
/* Copyright (C) 2026 Zetik Contributors
 *
 * SPDX-License-Identifier: GPL-3.0-or-later
 *
 * Finds the directory that module versions before 2.0.0 were installed in.
 */

declare(strict_types=1);

final class ZetikOldInstall
{
    private const DIRECTORY = 'dolibarr_zetik_print';

    /**
     * @param string $moduleDir directory of the running module
     * @return array<int, string> old directories the administrator still has to delete
     */
    public static function directories(string $moduleDir, string $documentRoot): array
    {
        $found = [];
        foreach ([dirname($moduleDir), $documentRoot, $documentRoot . '/custom'] as $parent) {
            $candidate = $parent . '/' . self::DIRECTORY;
            if ($candidate !== $moduleDir && is_dir($candidate)) {
                $found[] = $candidate;
            }
        }
        return array_values(array_unique($found));
    }
}
