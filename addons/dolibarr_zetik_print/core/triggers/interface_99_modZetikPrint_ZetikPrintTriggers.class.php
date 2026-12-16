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
require_once dirname(__DIR__, 2) . '/class/ZetikEdgeClient.php';
require_once dirname(__DIR__, 2) . '/class/ZetikIdempotency.php';
require_once dirname(__DIR__, 2) . '/class/ZetikPayloadMapper.php';

class InterfaceZetikPrintTriggers extends DolibarrTriggers
{
    private ?ZetikHttpTransportInterface $transport = null;

    public function __construct(mixed $db, ?ZetikHttpTransportInterface $transport = null)
    {
        parent::__construct($db);
        $this->family = 'interface';
        $this->description = 'Dispatches verified Dolibarr shipment, order, product, stock, and manufacturing events to Zetik Edge.';
        $this->version = '1.0.0';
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
     * @return int <0 if error, 0 if skipped/no action, >0 if print dispatched
     */
    public function runTrigger(string $action, mixed $object, mixed $user, mixed $langs, mixed $conf): int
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

        $poolId = $rule->poolId !== '' ? $rule->poolId : $config->defaultPoolId;
        if ($poolId === '') {
            return 0;
        }

        $objectId = (is_object($object) && isset($object->id) && is_numeric($object->id))
            ? (int) $object->id
            : 0;
        if ($objectId <= 0) {
            return 0;
        }

        $entityId = (is_object($object) && isset($object->entity) && is_numeric($object->entity) && (int) $object->entity > 0)
            ? (int) $object->entity
            : 1;

        $objectType = ZetikPayloadMapper::objectTypeForEvent($action, $object);
        $variables = ZetikPayloadMapper::buildVariables($action, $object, $rule->fieldMap);
        $idempotencyKey = ZetikIdempotency::buildInitialKey($entityId, $action, $objectType, $objectId, 1);

        try {
            $client = new ZetikEdgeClient(
                baseUrl: $config->edgeUrl,
                apiKey: $config->apiKey,
                connectionMode: $config->connectionMode,
                nodeId: $config->nodeId,
                relayUrl: $config->relayUrl,
                timeoutSeconds: $config->timeoutSeconds,
                verifyTls: $config->verifyTls,
                transport: $this->transport
            );

            $client->printSingle(
                poolId: $poolId,
                idempotencyKey: $idempotencyKey,
                variables: $variables,
                templateCommitId: $rule->templateCommitId,
                format: $config->defaultFormat,
                quantity: $rule->quantity
            );
        } catch (ZetikClientException $err) {
            $msg = 'Zetik Edge print dispatch failed for ' . $action . ': ' . $err->getMessage();
            $this->error = $msg;
            $this->errors[] = $msg;
            return -1;
        }

        return 1;
    }
}
