<?php
/* Copyright (C) 2026 Zetik Contributors
 *
 * SPDX-License-Identifier: GPL-3.0-or-later
 *
 * Dolibarr hook class: the "Print Zetik Label" button of the shipment, order, product and MO cards.
 */

declare(strict_types=1);

require_once __DIR__ . '/ZetikAdminGuard.php';
require_once __DIR__ . '/ZetikConfig.php';
require_once __DIR__ . '/ZetikPrintDispatcher.php';
require_once __DIR__ . '/ZetikPrintNotice.php';

class ActionsZetikPrint
{
    /** @var array<string, string> card context => event whose print rule the button uses */
    public const SUPPORTED_CONTEXT_EVENTS = [
        'expeditioncard' => 'SHIPPING_VALIDATE',
        'ordercard' => 'ORDER_VALIDATE',
        'productcard' => 'PRODUCT_MODIFY',
        'mocard' => 'MO_MODIFY',
    ];

    private const PRINT_ACTION = 'zetik_print_label';
    private const STATUS_VALIDATED = 1;
    private const MO_STATUS_CANCELLED = 9;

    public mixed $db;
    public string $error = '';
    /** @var array<int, string> */
    public array $errors = [];

    // Untyped: after each call, core unsets these two (Dolibarr 18) or sets `resprints` to null (20).
    /** @var array<mixed> */
    public $results = [];
    /** @var string|null */
    public $resprints = null;

    public function __construct(mixed $db, private readonly ?ZetikHttpTransportInterface $transport = null)
    {
        $this->db = $db;
    }

    /**
     * Show the print button on a card.
     *
     * The form is printed here because the document cards ignore `resprints` for this hook.
     *
     * @param array<string, mixed> $parameters
     * @return int 0 to keep the standard buttons
     */
    public function addMoreActionsButtons(array $parameters, mixed &$object, mixed &$action, mixed $hookmanager): int
    {
        global $conf, $langs, $user;

        $context = self::supportedContext($parameters);
        if ($context === null || !is_object($object)) {
            return 0;
        }
        if (!self::mayPrint($context, $object, $user, ZetikConfig::fromDolibarrConf($conf))) {
            return 0;
        }

        $langs->load('zetikprint@zetikprint');
        $page = is_string($_SERVER['PHP_SELF'] ?? null) ? $_SERVER['PHP_SELF'] : '';
        $fields = [
            'token' => (string) newToken(),
            'action' => self::PRINT_ACTION,
            // Submitting the same page twice sends the same number, so it prints once.
            'zetik_print_number' => (string) random_int(1, PHP_INT_MAX),
        ];

        printf(
            '<form method="POST" action="%s" class="inline-block">',
            self::escape($page . '?id=' . ZetikPrintDispatcher::idOf($object))
        );
        foreach ($fields as $name => $value) {
            printf('<input type="hidden" name="%s" value="%s">', self::escape($name), self::escape($value));
        }
        printf(
            '<button type="submit" class="butAction">%s</button></form>',
            self::escape($langs->transnoentitiesnoconv('ZetikPrintLabel'))
        );

        return 0;
    }

    /**
     * Print the label when the button is clicked.
     *
     * @param array<string, mixed> $parameters
     * @return int 0 to keep the standard actions
     */
    public function doActions(array $parameters, mixed &$object, mixed &$action, mixed $hookmanager): int
    {
        global $conf, $langs, $user;

        $context = self::supportedContext($parameters);
        if ($action !== self::PRINT_ACTION || $context === null || !is_object($object)) {
            return 0;
        }

        $langs->load('zetikprint@zetikprint');
        $config = ZetikConfig::fromDolibarrConf($conf);
        $number = self::postedPrintNumber();
        if ($number === null || !self::isGenuinePost() || !self::mayPrint($context, $object, $user, $config)) {
            setEventMessages($langs->transnoentitiesnoconv('ZetikPrintRefused'), null, 'errors');
            return 0;
        }

        $event = self::SUPPORTED_CONTEXT_EVENTS[$context];
        $dispatcher = new ZetikPrintDispatcher($config, $this->transport);
        $outcome = $dispatcher->printOnRequest($event, $object, $number, (string) $user->login);
        if ($outcome->status === ZetikPrintStatus::Printed) {
            setEventMessages($langs->transnoentitiesnoconv('ZetikLabelPrinted'), null, 'mesgs');
        } else {
            ZetikPrintNotice::warn($outcome, $event, $object, $langs);
        }

        return 0;
    }

    private static function mayPrint(string $context, object $object, object $user, ZetikConfig $config): bool
    {
        return $config->isConfigured()
            && ZetikPrintDispatcher::idOf($object) > 0
            && self::isPrintableStatus($context, $object)
            && self::mayChange($context, $object, $user)
            && (new ZetikPrintDispatcher($config))->poolIdFor(self::SUPPORTED_CONTEXT_EVENTS[$context]) !== '';
    }

    private static function isPrintableStatus(string $context, object $object): bool
    {
        if ($context === 'productcard') {
            return true;
        }

        // Dolibarr 18 orders use `statut`; later versions use `status`.
        $status = (int) ($object->status ?? $object->statut ?? 0);
        if ($context === 'mocard' && $status === self::MO_STATUS_CANCELLED) {
            return false;
        }
        return $status >= self::STATUS_VALIDATED;
    }

    /** Dolibarr's own create/modify right on the document of this card. */
    private static function mayChange(string $context, object $object, object $user): bool
    {
        [$module, $permission] = match ($context) {
            'expeditioncard' => ['expedition', 'creer'],
            'ordercard' => ['commande', 'creer'],
            'productcard' => [(int) ($object->type ?? 0) === 1 ? 'service' : 'produit', 'creer'],
            'mocard' => ['mrp', 'write'],
        };
        return (bool) $user->hasRight($module, $permission);
    }

    private static function isGenuinePost(): bool
    {
        $method = $_SERVER['REQUEST_METHOD'] ?? '';
        $token = $_POST['token'] ?? '';
        try {
            ZetikAdminGuard::verifyPostAndCsrf(
                is_string($method) ? $method : '',
                is_string($token) ? $token : '',
                (string) currentToken()
            );
        } catch (ZetikCsrfException) {
            return false;
        }
        return true;
    }

    private static function postedPrintNumber(): ?int
    {
        $number = filter_var($_POST['zetik_print_number'] ?? null, FILTER_VALIDATE_INT, [
            'options' => ['min_range' => 1],
        ]);
        return is_int($number) ? $number : null;
    }

    /**
     * @param array<string, mixed> $parameters
     */
    private static function supportedContext(array $parameters): ?string
    {
        $contexts = explode(':', (string) ($parameters['currentcontext'] ?? $parameters['context'] ?? ''));
        foreach ($contexts as $context) {
            if (isset(self::SUPPORTED_CONTEXT_EVENTS[$context])) {
                return $context;
            }
        }
        return null;
    }

    private static function escape(string $text): string
    {
        return htmlspecialchars($text, ENT_QUOTES | ENT_SUBSTITUTE, 'UTF-8');
    }
}
