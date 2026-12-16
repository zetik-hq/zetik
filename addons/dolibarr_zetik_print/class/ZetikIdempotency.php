<?php
/* Copyright (C) 2026 Zetik Contributors
 *
 * SPDX-License-Identifier: GPL-3.0-or-later
 *
 * Deterministic Idempotency-Key builders for Dolibarr-to-Zetik print dispatch.
 */

declare(strict_types=1);

final class ZetikIdempotency
{
    public static function buildInitialKey(
        int $entityId,
        string $eventAction,
        string $objectType,
        int $objectId,
        int $seq = 1
    ): string {
        $entity = self::validatePositiveInt($entityId, 'entityId');
        $event = self::validateSegment($eventAction, 'eventAction');
        $type = self::validateSegment($objectType, 'objectType');
        $id = self::validatePositiveInt($objectId, 'objectId');
        $version = self::validatePositiveInt($seq, 'seq');

        return sprintf('dolibarr:%d:%s:%s:%d:v%d', $entity, $event, $type, $id, $version);
    }

    public static function buildReprintKey(
        int $entityId,
        string $objectType,
        int $objectId,
        int $seq
    ): string {
        $entity = self::validatePositiveInt($entityId, 'entityId');
        $type = self::validateSegment($objectType, 'objectType');
        $id = self::validatePositiveInt($objectId, 'objectId');
        $reprintSeq = self::validatePositiveInt($seq, 'seq');

        return sprintf('dolibarr:%d:%s:%d:reprint:%d', $entity, $type, $id, $reprintSeq);
    }

    private static function validateSegment(string $value, string $fieldName): string
    {
        $cleaned = trim($value);
        if ($cleaned === '') {
            throw new InvalidArgumentException("{$fieldName} must not be empty");
        }
        if (str_contains($cleaned, ':') || preg_match('/\s/', $cleaned) === 1) {
            throw new InvalidArgumentException("{$fieldName} must not contain ':' or whitespace");
        }
        return $cleaned;
    }

    private static function validatePositiveInt(int $value, string $fieldName): int
    {
        if ($value <= 0) {
            throw new InvalidArgumentException("{$fieldName} must be a positive integer");
        }
        return $value;
    }
}
