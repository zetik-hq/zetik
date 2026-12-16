<?php
/* Copyright (C) 2026 Zetik Contributors
 *
 * SPDX-License-Identifier: GPL-3.0-or-later
 *
 * Self-describing `ztk_pair_<base64url>` pairing key decoder and validator.
 */

declare(strict_types=1);

class ZetikPairingException extends InvalidArgumentException
{
}

final class ZetikPairingPayload
{
    public function __construct(
        public readonly string $edgeUrl,
        public readonly string $nodeId,
        public readonly string $token,
        public readonly ?string $relayUrl = null
    ) {
    }

    public function connectionMode(): string
    {
        return $this->relayUrl !== null && $this->relayUrl !== '' ? 'cloud_relay' : 'lan';
    }

    /**
     * Redact pairing token from var_dump/print_r output.
     *
     * @return array<string, mixed>
     */
    public function __debugInfo(): array
    {
        return [
            'nodeId' => $this->nodeId,
            'edgeUrl' => $this->edgeUrl,
            'relayUrl' => $this->relayUrl,
            'connectionMode' => $this->connectionMode(),
            'token' => '[REDACTED]',
        ];
    }
}

final class ZetikPairing
{
    public const PREFIX = 'ztk_pair_';
    public const MAX_KEY_BYTES = 4096;

    public static function decode(string $rawKey): ZetikPairingPayload
    {
        $trimmed = trim($rawKey);
        if (strlen($trimmed) > self::MAX_KEY_BYTES) {
            throw new ZetikPairingException('pairing key exceeds maximum allowed length');
        }
        if (!str_starts_with($trimmed, self::PREFIX)) {
            throw new ZetikPairingException('pairing key must start with `' . self::PREFIX . '`');
        }

        $encoded = substr($trimmed, strlen(self::PREFIX));
        if ($encoded === '') {
            throw new ZetikPairingException('pairing key payload is empty');
        }

        $padded = strtr($encoded, '-_', '+/');
        $rem = strlen($padded) % 4;
        if ($rem !== 0) {
            $padded .= str_repeat('=', 4 - $rem);
        }

        $decodedBytes = base64_decode($padded, true);
        if ($decodedBytes === false) {
            throw new ZetikPairingException('invalid base64url encoding in pairing key');
        }

        try {
            $data = json_decode($decodedBytes, true, 16, JSON_THROW_ON_ERROR);
        } catch (JsonException $err) {
            throw new ZetikPairingException('invalid JSON payload in pairing key: ' . $err->getMessage(), 0, $err);
        }

        if (!is_array($data)) {
            throw new ZetikPairingException('pairing key payload must be a JSON object');
        }

        $nodeId = $data['node_id'] ?? null;
        $token = $data['token'] ?? null;
        $edgeUrl = $data['edge_url'] ?? null;
        $relayUrl = $data['relay_url'] ?? null;

        if (!is_string($nodeId) || trim($nodeId) === '') {
            throw new ZetikPairingException('pairing key must contain a non-empty `node_id`');
        }
        if (!is_string($token) || trim($token) === '') {
            throw new ZetikPairingException('pairing key must contain a non-empty `token`');
        }
        if (!is_string($edgeUrl)) {
            throw new ZetikPairingException('edge_url must be a valid http(s) URL');
        }

        $validatedEdgeUrl = self::validateHttpUrl($edgeUrl, 'edge_url');
        $validatedRelayUrl = null;
        if ($relayUrl !== null && $relayUrl !== '') {
            if (!is_string($relayUrl)) {
                throw new ZetikPairingException('relay_url must be a valid http(s) URL');
            }
            $validatedRelayUrl = self::validateHttpUrl($relayUrl, 'relay_url');
        }

        return new ZetikPairingPayload(
            edgeUrl: $validatedEdgeUrl,
            nodeId: trim($nodeId),
            token: trim($token),
            relayUrl: $validatedRelayUrl
        );
    }

    public static function validateHttpUrl(string $rawUrl, string $fieldName): string
    {
        $cleaned = rtrim(trim($rawUrl), '/');
        $parts = parse_url($cleaned);
        if (!is_array($parts)) {
            throw new ZetikPairingException("{$fieldName} must be a valid http(s) URL");
        }
        $scheme = strtolower((string) ($parts['scheme'] ?? ''));
        $host = (string) ($parts['host'] ?? '');
        if (!in_array($scheme, ['http', 'https'], true) || $host === '') {
            throw new ZetikPairingException("{$fieldName} must be a valid http(s) URL");
        }
        return $cleaned;
    }
}
