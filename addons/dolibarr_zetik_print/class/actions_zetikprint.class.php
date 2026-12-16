<?php
/* Copyright (C) 2026 Zetik Contributors
 *
 * SPDX-License-Identifier: GPL-3.0-or-later
 *
 * Dolibarr UI hook class rendering "Print Label" actions on shipment, order, product, and MO cards.
 */

declare(strict_types=1);

require_once __DIR__ . '/ZetikConfig.php';

class ActionsZetikPrint
{
    /** @var array<string, string> */
    public const SUPPORTED_CONTEXT_EVENTS = [
        'expeditioncard' => 'SHIPPING_VALIDATE',
        'ordercard' => 'ORDER_VALIDATE',
        'productcard' => 'PRODUCT_MODIFY',
        'mocard' => 'MO_MODIFY',
    ];

    public mixed $db;
    public string $resprints = '';
    public string $error = '';
    /** @var array<int, string> */
    public array $errors = [];

    public function __construct(mixed $db)
    {
        $this->db = $db;
    }

    /**
     * Render the "Print Zetik Label" button on supported Dolibarr object cards.
     *
     * @param array<string, mixed> $parameters
     * @return int 0 to keep standard Dolibarr actions intact
     */
    public function addMoreActionsButtons(
        array $parameters,
        mixed &$object,
        string &$action,
        mixed $hookmanager,
        mixed $confOverride = null
    ): int {
        $matchedContext = $this->resolveSupportedContext($parameters);
        if ($matchedContext === null) {
            return 0;
        }

        $conf = $confOverride ?? ($GLOBALS['conf'] ?? null);
        $config = ZetikConfig::fromDolibarrConf($conf);
        if (!$config->isConfigured()) {
            return 0;
        }

        $objectId = (is_object($object) && isset($object->id) && is_numeric($object->id))
            ? (int) $object->id
            : 0;
        if ($objectId <= 0) {
            return 0;
        }

        $eventName = self::SUPPORTED_CONTEXT_EVENTS[$matchedContext];
        $ref = (is_object($object) && isset($object->ref) && is_scalar($object->ref))
            ? (string) $object->ref
            : '';

        $basePath = (isset($_SERVER['PHP_SELF']) && is_string($_SERVER['PHP_SELF']) && $_SERVER['PHP_SELF'] !== '')
            ? $_SERVER['PHP_SELF']
            : 'card.php';

        $token = function_exists('newToken') ? (string) newToken() : '';
        $query = http_build_query([
            'id' => $objectId,
            'action' => 'zetik_print_label',
            'zetik_event' => $eventName,
            'token' => $token,
        ]);

        $href = htmlspecialchars($basePath . '?' . $query, ENT_QUOTES | ENT_SUBSTITUTE, 'UTF-8');
        $title = htmlspecialchars(
            $ref !== '' ? "Print Zetik label for {$ref}" : 'Print Zetik label',
            ENT_QUOTES | ENT_SUBSTITUTE,
            'UTF-8'
        );
        $label = 'Print Zetik Label';

        $this->resprints .= sprintf(
            '<a class="butAction" href="%s" title="%s">%s</a>',
            $href,
            $title,
            $label
        );

        return 0;
    }

    /**
     * @param array<string, mixed> $parameters
     */
    private function resolveSupportedContext(array $parameters): ?string
    {
        $candidates = [];
        if (isset($parameters['currentcontext']) && is_string($parameters['currentcontext'])) {
            $candidates[] = $parameters['currentcontext'];
        }
        if (isset($parameters['context']) && is_string($parameters['context'])) {
            foreach (explode(':', $parameters['context']) as $part) {
                $candidates[] = trim($part);
            }
        }

        foreach ($candidates as $ctx) {
            if (isset(self::SUPPORTED_CONTEXT_EVENTS[$ctx])) {
                return $ctx;
            }
        }

        return null;
    }
}
