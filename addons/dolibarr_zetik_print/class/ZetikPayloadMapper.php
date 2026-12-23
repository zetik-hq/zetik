<?php
/* Copyright (C) 2026 Zetik Contributors
 *
 * SPDX-License-Identifier: GPL-3.0-or-later
 *
 * Pure-PHP payload mapper converting verified Dolibarr business objects into Zetik template variables.
 */

declare(strict_types=1);

final class ZetikPayloadMapper
{
    public const MAX_VALUE_LEN = 1024;

    /**
     * Verified Dolibarr core trigger actions supported by this addon.
     * Note: unverified `MO_PRODUCE` is intentionally excluded in favor of `MO_MODIFY`.
     *
     * @var array<int, string>
     */
    public const SUPPORTED_EVENTS = [
        'SHIPPING_VALIDATE',
        'ORDER_VALIDATE',
        'PRODUCT_MODIFY',
        'STOCK_MOVEMENT',
        'MO_MODIFY',
    ];

    /** @var array<string, string> */
    private const EVENT_OBJECT_TYPES = [
        'SHIPPING_VALIDATE' => 'shipping',
        'ORDER_VALIDATE' => 'commande',
        'PRODUCT_MODIFY' => 'product',
        'STOCK_MOVEMENT' => 'stock_movement',
        'MO_MODIFY' => 'mo',
    ];

    public static function isSupportedEvent(string $action): bool
    {
        return in_array($action, self::SUPPORTED_EVENTS, true);
    }

    public static function objectTypeForEvent(string $action, mixed $object = null): string
    {
        if (isset(self::EVENT_OBJECT_TYPES[$action])) {
            return self::EVENT_OBJECT_TYPES[$action];
        }
        if (is_object($object) && isset($object->element) && is_string($object->element) && trim($object->element) !== '') {
            return preg_replace('/[^a-zA-Z0-9._-]/', '_', trim($object->element)) ?: 'object';
        }
        return 'object';
    }

    /**
     * Extract normalized template variables from a Dolibarr object for a supported trigger action.
     *
     * @param array<string, string> $fieldMap Optional template_var => dot.path overrides
     * @param string $productRef Product of a stock movement or manufacturing order, which only hold its id
     * @return array<string, string|int|bool>
     */
    public static function buildVariables(
        string $action,
        mixed $object,
        array $fieldMap = [],
        string $productRef = ''
    ): array {
        if (!self::isSupportedEvent($action)) {
            throw new InvalidArgumentException("Unsupported Dolibarr trigger event: {$action}");
        }

        $vars = [
            'event' => $action,
            'object_type' => self::objectTypeForEvent($action, $object),
            'object_id' => self::extractInt($object, 'id', 0),
            'entity' => max(1, self::extractInt($object, 'entity', 1)),
        ];

        switch ($action) {
            case 'SHIPPING_VALIDATE':
                $vars['ref'] = self::extractString($object, 'ref');
                $vars['tracking_number'] = self::extractString($object, 'tracking_number');
                $vars['date_delivery'] = self::extractString($object, 'date_delivery');
                $vars['weight'] = self::extractString($object, 'weight');
                $vars['thirdparty_name'] = self::extractString($object, 'thirdparty.name');
                $vars['lines_count'] = self::extractCount($object, 'lines');
                break;

            case 'ORDER_VALIDATE':
                $vars['ref'] = self::extractString($object, 'ref');
                $vars['ref_client'] = self::extractString($object, 'ref_client');
                $vars['date_commande'] = self::extractString($object, 'date_commande');
                $vars['total_ttc'] = self::extractString($object, 'total_ttc');
                $vars['thirdparty_name'] = self::extractString($object, 'thirdparty.name');
                $vars['lines_count'] = self::extractCount($object, 'lines');
                break;

            case 'PRODUCT_MODIFY':
                $vars['ref'] = self::extractString($object, 'ref');
                $vars['label'] = self::extractString($object, 'label');
                $vars['barcode'] = self::extractString($object, 'barcode');
                $vars['barcode_type'] = self::extractString($object, 'barcode_type');
                $vars['weight'] = self::extractString($object, 'weight');
                $vars['price'] = self::extractString($object, 'price');
                break;

            case 'STOCK_MOVEMENT':
                $vars['product_id'] = self::extractInt($object, 'product_id', 0);
                $vars['product_ref'] = $productRef;
                $vars['warehouse_id'] = self::extractInt($object, 'warehouse_id', 0);
                $vars['qty'] = self::extractString($object, 'qty');
                $vars['batch'] = self::extractString($object, 'batch');
                $vars['eatby'] = self::extractString($object, 'eatby');
                $vars['sellby'] = self::extractString($object, 'sellby');
                $vars['label'] = self::extractString($object, 'label');
                $vars['movement_code'] = self::extractString($object, 'inventorycode');
                break;

            case 'MO_MODIFY':
                $vars['ref'] = self::extractString($object, 'ref');
                $vars['label'] = self::extractString($object, 'label');
                $vars['qty'] = self::extractString($object, 'qty');
                $vars['product_ref'] = $productRef;
                $vars['status'] = self::extractString($object, 'status');
                $vars['mrptype'] = self::extractString($object, 'mrptype');
                break;
        }

        foreach ($fieldMap as $varKey => $pathExpr) {
            $cleanedKey = trim($varKey);
            if ($cleanedKey === '') {
                continue;
            }
            $vars[$cleanedKey] = self::extractString($object, $pathExpr);
        }

        return $vars;
    }

    private static function resolvePath(mixed $source, string $path): mixed
    {
        // While core validates a document, `ref` still holds the provisional "(PROV12)"
        // and `newref` the number the document is about to get.
        if ($path === 'ref' && is_object($source) && isset($source->newref) && (string) $source->newref !== '') {
            return $source->newref;
        }

        $current = $source;
        foreach (explode('.', $path) as $segment) {
            if (is_object($current) && isset($current->{$segment})) {
                $current = $current->{$segment};
            } elseif (is_array($current) && array_key_exists($segment, $current)) {
                $current = $current[$segment];
            } else {
                return null;
            }
        }
        return $current;
    }

    private static function extractString(mixed $source, string $path): string
    {
        $val = self::resolvePath($source, $path);
        if ($val === null || !is_scalar($val)) {
            return '';
        }
        $str = trim((string) $val);
        if (strlen($str) > self::MAX_VALUE_LEN) {
            $str = substr($str, 0, self::MAX_VALUE_LEN);
        }
        return $str;
    }

    private static function extractInt(mixed $source, string $path, int $default): int
    {
        $val = self::resolvePath($source, $path);
        if (is_int($val)) {
            return $val;
        }
        if (is_numeric($val)) {
            return (int) $val;
        }
        return $default;
    }

    private static function extractCount(mixed $source, string $path): int
    {
        $val = self::resolvePath($source, $path);
        return is_array($val) ? count($val) : 0;
    }
}
