<?php
/* Copyright (C) 2026 Zetik Contributors
 *
 * SPDX-License-Identifier: GPL-3.0-or-later
 *
 * Turns a Dolibarr document into one Zetik Edge print and reports what happened to it.
 */

declare(strict_types=1);

require_once __DIR__ . '/ZetikConfig.php';
require_once __DIR__ . '/ZetikEdgeClient.php';
require_once __DIR__ . '/ZetikIdempotency.php';
require_once __DIR__ . '/ZetikPayloadMapper.php';

enum ZetikPrintStatus
{
    case Printed;
    case Failed;
    /** The Edge got the request but its answer never came back. */
    case Unconfirmed;
}

final class ZetikPrintOutcome
{
    public function __construct(
        public readonly ZetikPrintStatus $status,
        public readonly string $detail = ''
    ) {
    }
}

final class ZetikPrintDispatcher
{
    /** A user who validates a document waits for the print, so an automatic print gives up early. */
    private const EVENT_TIMEOUT_SECONDS = 5.0;

    public function __construct(
        private readonly ZetikConfig $config,
        private readonly ?ZetikHttpTransportInterface $transport = null
    ) {
    }

    /**
     * Pool that prints the labels of this event, or '' when none is configured.
     */
    public function poolIdFor(string $action): string
    {
        $rule = $this->config->ruleForEvent($action);
        return $rule !== null && $rule->poolId !== '' ? $rule->poolId : $this->config->defaultPoolId;
    }

    /**
     * Print the label of a document event.
     *
     * Never throws: a print problem must not cancel the document operation that caused it.
     */
    public function printForEvent(string $action, object $object): ZetikPrintOutcome
    {
        return $this->dispatch(
            $action,
            $object,
            static fn (array $label): string => ZetikIdempotency::buildInitialKey(
                self::entityOf($object),
                $action,
                ZetikPayloadMapper::objectTypeForEvent($action, $object),
                self::idOf($object),
                $label
            ),
            min($this->config->timeoutSeconds, self::EVENT_TIMEOUT_SECONDS)
        );
    }

    /**
     * Print the label again because a user asked for it. Never throws.
     *
     * @param int $printNumber one-time number of the click; the same number prints once
     */
    public function printOnRequest(
        string $action,
        object $object,
        int $printNumber,
        string $operator
    ): ZetikPrintOutcome {
        return $this->dispatch(
            $action,
            $object,
            static fn (): string => ZetikIdempotency::buildReprintKey(
                self::entityOf($object),
                ZetikPayloadMapper::objectTypeForEvent($action, $object),
                self::idOf($object),
                $printNumber
            ),
            $this->config->timeoutSeconds,
            $operator
        );
    }

    /**
     * @param callable(array<string, mixed>): string $keyOf
     */
    private function dispatch(
        string $action,
        object $object,
        callable $keyOf,
        float $timeoutSeconds,
        ?string $operator = null
    ): ZetikPrintOutcome {
        try {
            $rule = $this->config->ruleForEvent($action);
            $label = [
                'poolId' => $this->poolIdFor($action),
                'variables' => ZetikPayloadMapper::buildVariables(
                    $action,
                    $object,
                    $rule?->fieldMap ?? [],
                    self::productRefOf($action, $object)
                ),
                'templateCommitId' => $rule?->templateCommitId,
                'format' => $this->config->defaultFormat,
                'quantity' => $rule?->quantity ?? 1,
            ];
            $client = new ZetikEdgeClient(
                baseUrl: $this->config->edgeUrl,
                apiKey: $this->config->apiKey,
                connectionMode: $this->config->connectionMode,
                nodeId: $this->config->nodeId,
                relayUrl: $this->config->relayUrl,
                timeoutSeconds: $timeoutSeconds,
                verifyTls: $this->config->verifyTls,
                transport: $this->transport
            );
            $job = $client->printSingle(...$label, idempotencyKey: $keyOf($label), reprintOperator: $operator);
        } catch (ZetikUnconfirmedException $err) {
            return new ZetikPrintOutcome(ZetikPrintStatus::Unconfirmed, $err->getMessage());
        } catch (Throwable $err) {
            return new ZetikPrintOutcome(ZetikPrintStatus::Failed, $err->getMessage());
        }

        // The Edge answers 200 when it replays a job that failed the first time.
        if (($job['status'] ?? null) === 'FAILED') {
            return new ZetikPrintOutcome(
                ZetikPrintStatus::Failed,
                sprintf('Zetik Edge job %s failed', self::textOf($job['job_id'] ?? null))
            );
        }

        return new ZetikPrintOutcome(ZetikPrintStatus::Printed);
    }

    /**
     * Reference of the product a stock movement or manufacturing order is about.
     *
     * Core gives these objects a product id but no reference.
     *
     * @throws RuntimeException when the product cannot be read: a label without it is useless
     */
    private static function productRefOf(string $action, object $object): string
    {
        $productId = (int) match ($action) {
            'STOCK_MOVEMENT' => $object->product_id ?? 0,
            'MO_MODIFY' => $object->fk_product ?? 0,
            default => 0,
        };
        if ($productId <= 0) {
            return '';
        }

        if (!class_exists('Product')) {
            require_once DOL_DOCUMENT_ROOT . '/product/class/product.class.php';
        }
        $product = new Product($object->db);
        if ($product->fetch($productId) <= 0) {
            throw new RuntimeException("Dolibarr product {$productId} could not be read");
        }
        return (string) $product->ref;
    }

    private static function textOf(mixed $value): string
    {
        return is_scalar($value) ? (string) $value : 'unknown';
    }

    public static function idOf(object $object): int
    {
        return isset($object->id) && is_numeric($object->id) ? (int) $object->id : 0;
    }

    private static function entityOf(object $object): int
    {
        return isset($object->entity) && is_numeric($object->entity) ? max(1, (int) $object->entity) : 1;
    }
}
