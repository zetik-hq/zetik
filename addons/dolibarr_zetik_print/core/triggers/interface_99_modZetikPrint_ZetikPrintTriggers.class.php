<?php
/* Copyright (C) 2026 Zetik Contributors
 *
 * SPDX-License-Identifier: GPL-3.0-or-later
 *
 * Dolibarr core trigger handler dispatching verified logistics and manufacturing events to Zetik Edge.
 */

declare(strict_types=1);

if (!class_exists('DolibarrTriggers')) {
    $dolTriggersPath = defined('DOL_DOCUMENT_ROOT') ? DOL_DOCUMENT_ROOT . '/core/triggers/dolibarrtriggers.class.php' : '';
    if ($dolTriggersPath !== '' && file_exists($dolTriggersPath)) {
        require_once $dolTriggersPath;
    }
}

require_once dirname(__DIR__, 2) . '/class/ZetikConfig.php';
require_once dirname(__DIR__, 2) . '/class/ZetikPayloadMapper.php';
require_once dirname(__DIR__, 2) . '/class/ZetikPrintDispatcher.php';
require_once dirname(__DIR__, 2) . '/class/ZetikPrintNotice.php';

class InterfaceZetikPrintTriggers extends DolibarrTriggers
{
    private ?ZetikHttpTransportInterface $transport = null;

    public function __construct(mixed $db, ?ZetikHttpTransportInterface $transport = null)
    {
        parent::__construct($db);
        $this->family = 'interface';
        $this->description = 'Dispatches verified Dolibarr shipment, order, product, stock, and manufacturing events to Zetik Edge.';
        $this->version = '2.0.0';
        $this->picto = 'fa-print';
        $this->transport = $transport;
    }

    public function setTransport(?ZetikHttpTransportInterface $transport): void
    {
        $this->transport = $transport;
    }

    /**
     * Handle Dolibarr business event triggers.
     *
     * Supported verified actions:
     *   - SHIPPING_VALIDATE
     *   - ORDER_VALIDATE
     *   - PRODUCT_MODIFY
     *   - STOCK_MOVEMENT
     *   - MO_MODIFY
     *
     * Note: unverified `MO_PRODUCE` is intentionally excluded.
     *
     * The signature must stay the core's: a parameter type or return type that DolibarrTriggers
     * does not declare is a fatal error as soon as core loads this file.
     *
     * @param string $action
     * @param object $object
     * @return int 1 if the label printed, 0 otherwise. Never negative: core would cancel the document.
     */
    public function runTrigger($action, $object, User $user, Translate $langs, Conf $conf)
    {
        if (!ZetikPayloadMapper::isSupportedEvent($action)) {
            return 0;
        }

        $config = ZetikConfig::fromDolibarrConf($conf);
        if (!$config->isConfigured()) {
            return 0;
        }

        $rule = $config->ruleForEvent($action);
        if ($rule === null || !$rule->enabled) {
            return 0;
        }

        $dispatcher = new ZetikPrintDispatcher($config, $this->transport);
        if ($dispatcher->poolIdFor($action) === '' || ZetikPrintDispatcher::idOf($object) <= 0) {
            return 0;
        }

        $outcome = $dispatcher->printForEvent($action, $object);
        if ($outcome->status === ZetikPrintStatus::Printed) {
            return 1;
        }

        ZetikPrintNotice::warn($outcome, $action, $object, $langs);
        return 0;
    }
}
