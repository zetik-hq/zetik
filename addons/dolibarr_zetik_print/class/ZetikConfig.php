<?php
/* Copyright (C) 2026 Zetik Contributors
 *
 * SPDX-License-Identifier: GPL-3.0-or-later
 *
 * Configuration value object and Dolibarr `$conf->global` loader.
 */

declare(strict_types=1);

final class ZetikEventRule
{
    /**
     * @param array<string, string> $fieldMap
     */
    public function __construct(
        public readonly bool $enabled,
        public readonly string $poolId,
        public readonly ?string $templateCommitId = null,
        public readonly int $quantity = 1,
        public readonly array $fieldMap = []
    ) {
    }
}

final class ZetikConfig
{
    public const MAX_MAPPINGS_JSON_BYTES = 65536;

    /**
     * @param array<string, ZetikEventRule> $eventRules
     */
    public function __construct(
        public readonly string $edgeUrl,
        public readonly string $apiKey,
        public readonly string $connectionMode = 'lan',
        public readonly ?string $nodeId = null,
        public readonly ?string $relayUrl = null,
        public readonly string $defaultPoolId = '',
        public readonly string $defaultFormat = 'ZPL2',
        public readonly bool $verifyTls = true,
        public readonly float $timeoutSeconds = 15.0,
        public readonly array $eventRules = []
    ) {
    }

    public static function fromDolibarrConf(mixed $conf): self
    {
        $edgeUrl = self::readGlobal($conf, 'ZETIK_EDGE_URL');
        $apiKey = self::readGlobal($conf, 'ZETIK_API_KEY');
        $connectionMode = self::readGlobal($conf, 'ZETIK_CONNECTION_MODE', 'lan');
        if (!in_array($connectionMode, ['lan', 'cloud_relay'], true)) {
            $connectionMode = 'lan';
        }
        $nodeId = self::readGlobal($conf, 'ZETIK_NODE_ID');
        $relayUrl = self::readGlobal($conf, 'ZETIK_RELAY_URL');
        $defaultPoolId = self::readGlobal($conf, 'ZETIK_DEFAULT_POOL_ID');
        $defaultFormat = self::readGlobal($conf, 'ZETIK_DEFAULT_FORMAT', 'ZPL2');
        $verifyTlsRaw = self::readGlobal($conf, 'ZETIK_VERIFY_TLS', '1');
        $verifyTls = !in_array(strtolower($verifyTlsRaw), ['0', 'false', 'no'], true);
        $timeoutRaw = self::readGlobal($conf, 'ZETIK_TIMEOUT_SECONDS', '15');
        $timeoutSeconds = is_numeric($timeoutRaw) ? max(1.0, min(60.0, (float) $timeoutRaw)) : 15.0;

        $rulesJson = self::readGlobal($conf, 'ZETIK_EVENT_MAPPINGS_JSON');
        $rules = self::parseEventRules($rulesJson, $defaultPoolId);

        return new self(
            edgeUrl: $edgeUrl,
            apiKey: $apiKey,
            connectionMode: $connectionMode,
            nodeId: $nodeId !== '' ? $nodeId : null,
            relayUrl: $relayUrl !== '' ? $relayUrl : null,
            defaultPoolId: $defaultPoolId,
            defaultFormat: $defaultFormat !== '' ? $defaultFormat : 'ZPL2',
            verifyTls: $verifyTls,
            timeoutSeconds: $timeoutSeconds,
            eventRules: $rules
        );
    }

    public function isConfigured(): bool
    {
        return trim($this->edgeUrl) !== '' && trim($this->apiKey) !== '';
    }

    public function ruleForEvent(string $action): ?ZetikEventRule
    {
        return $this->eventRules[$action] ?? null;
    }

    /**
     * Redact API key from var_dump/print_r output.
     *
     * @return array<string, mixed>
     */
    public function __debugInfo(): array
    {
        return [
            'edgeUrl' => $this->edgeUrl,
            'connectionMode' => $this->connectionMode,
            'nodeId' => $this->nodeId,
            'relayUrl' => $this->relayUrl,
            'defaultPoolId' => $this->defaultPoolId,
            'defaultFormat' => $this->defaultFormat,
            'verifyTls' => $this->verifyTls,
            'timeoutSeconds' => $this->timeoutSeconds,
            'eventRuleCount' => count($this->eventRules),
            'apiKey' => '[REDACTED]',
        ];
    }

    /**
     * @return array<string, ZetikEventRule>
     */
    public static function parseEventRules(string $json, string $fallbackPoolId = ''): array
    {
        $trimmed = trim($json);
        if ($trimmed === '' || strlen($trimmed) > self::MAX_MAPPINGS_JSON_BYTES) {
            return [];
        }

        try {
            $decoded = json_decode($trimmed, true, 16, JSON_THROW_ON_ERROR);
        } catch (JsonException) {
            return [];
        }

        if (!is_array($decoded)) {
            return [];
        }

        $rules = [];
        foreach ($decoded as $eventName => $rawRule) {
            if (!is_string($eventName) || !is_array($rawRule)) {
                continue;
            }
            $enabled = (bool) ($rawRule['enabled'] ?? false);
            $poolId = isset($rawRule['pool_id']) && is_string($rawRule['pool_id']) && trim($rawRule['pool_id']) !== ''
                ? trim($rawRule['pool_id'])
                : trim($fallbackPoolId);
            $templateCommitId = isset($rawRule['template_commit_id']) && is_string($rawRule['template_commit_id']) && trim($rawRule['template_commit_id']) !== ''
                ? trim($rawRule['template_commit_id'])
                : null;
            $qty = isset($rawRule['quantity']) && is_numeric($rawRule['quantity'])
                ? max(1, (int) $rawRule['quantity'])
                : 1;

            $fieldMap = [];
            if (isset($rawRule['field_map']) && is_array($rawRule['field_map'])) {
                foreach ($rawRule['field_map'] as $varKey => $pathExpr) {
                    if (is_string($varKey) && is_string($pathExpr) && trim($varKey) !== '' && trim($pathExpr) !== '') {
                        $fieldMap[trim($varKey)] = trim($pathExpr);
                    }
                }
            }

            $rules[trim($eventName)] = new ZetikEventRule(
                enabled: $enabled,
                poolId: $poolId,
                templateCommitId: $templateCommitId,
                quantity: $qty,
                fieldMap: $fieldMap
            );
        }

        return $rules;
    }

    private static function readGlobal(mixed $conf, string $key, string $default = ''): string
    {
        if (is_object($conf) && isset($conf->global) && is_object($conf->global) && isset($conf->global->{$key})) {
            $val = $conf->global->{$key};
            if (is_scalar($val)) {
                return trim((string) $val);
            }
        }
        return $default;
    }
}
