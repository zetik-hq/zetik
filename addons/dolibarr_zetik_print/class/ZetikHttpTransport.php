<?php
/* Copyright (C) 2026 Zetik Contributors
 *
 * SPDX-License-Identifier: GPL-3.0-or-later
 *
 * Zero-dependency HTTP transport interface and native PHP implementation.
 */

declare(strict_types=1);

final class ZetikHttpResponse
{
    /**
     * @param array<string, string> $headers
     */
    public function __construct(
        public readonly int $statusCode,
        public readonly string $body,
        public readonly array $headers = []
    ) {
    }
}

/** The request left but no complete reply came back: the server may have acted on it. */
final class ZetikHttpNoReplyException extends RuntimeException
{
}

interface ZetikHttpTransportInterface
{
    /**
     * @param array<string, string> $headers
     */
    public function request(
        string $method,
        string $url,
        array $headers = [],
        ?string $body = null,
        float $timeoutSeconds = 15.0,
        bool $verifyTls = true
    ): ZetikHttpResponse;
}

final class ZetikNativeHttpTransport implements ZetikHttpTransportInterface
{
    public const MAX_RESPONSE_BYTES = 1048576;

    /**
     * @param array<string, string> $headers
     */
    public function request(
        string $method,
        string $url,
        array $headers = [],
        ?string $body = null,
        float $timeoutSeconds = 15.0,
        bool $verifyTls = true
    ): ZetikHttpResponse {
        if (function_exists('curl_init')) {
            return $this->requestWithCurl($method, $url, $headers, $body, $timeoutSeconds, $verifyTls);
        }
        return $this->requestWithStreams($method, $url, $headers, $body, $timeoutSeconds, $verifyTls);
    }

    /**
     * @param array<string, string> $headers
     */
    private function requestWithCurl(
        string $method,
        string $url,
        array $headers,
        ?string $body,
        float $timeoutSeconds,
        bool $verifyTls
    ): ZetikHttpResponse {
        $ch = curl_init($url);
        if ($ch === false) {
            throw new RuntimeException('Failed to initialize cURL handle');
        }

        $formattedHeaders = [];
        foreach ($headers as $name => $value) {
            $formattedHeaders[] = $name . ': ' . $value;
        }

        $responseHeaders = [];
        $responseBody = '';
        $overflow = false;

        curl_setopt_array($ch, [
            CURLOPT_CUSTOMREQUEST => strtoupper($method),
            CURLOPT_HTTPHEADER => $formattedHeaders,
            CURLOPT_TIMEOUT_MS => max(100, (int) round($timeoutSeconds * 1000)),
            CURLOPT_CONNECTTIMEOUT_MS => max(100, (int) round(min($timeoutSeconds, 5.0) * 1000)),
            CURLOPT_SSL_VERIFYPEER => $verifyTls,
            CURLOPT_SSL_VERIFYHOST => $verifyTls ? 2 : 0,
            CURLOPT_RETURNTRANSFER => false,
            CURLOPT_HEADERFUNCTION => static function ($curl, string $line) use (&$responseHeaders): int {
                $len = strlen($line);
                $parts = explode(':', $line, 2);
                if (count($parts) === 2) {
                    $responseHeaders[strtolower(trim($parts[0]))] = trim($parts[1]);
                }
                return $len;
            },
            CURLOPT_WRITEFUNCTION => static function ($curl, string $chunk) use (&$responseBody, &$overflow): int {
                if (strlen($responseBody) + strlen($chunk) > self::MAX_RESPONSE_BYTES) {
                    $overflow = true;
                    return 0;
                }
                $responseBody .= $chunk;
                return strlen($chunk);
            },
        ]);

        if ($body !== null) {
            curl_setopt($ch, CURLOPT_POSTFIELDS, $body);
        }

        $ok = curl_exec($ch);
        $statusCode = (int) curl_getinfo($ch, CURLINFO_RESPONSE_CODE);
        $errorMsg = curl_error($ch);
        // Stays at 0 until the connection, TLS included, is ready to carry the request.
        $requestSent = (float) curl_getinfo($ch, CURLINFO_PRETRANSFER_TIME) > 0.0;
        curl_close($ch);

        if ($overflow) {
            throw new RuntimeException('Response body exceeded maximum allowed size (' . self::MAX_RESPONSE_BYTES . ' bytes)');
        }
        if ($ok === false) {
            $errorMsg = $errorMsg !== '' ? $errorMsg : 'cURL request failed';
            throw $requestSent ? new ZetikHttpNoReplyException($errorMsg) : new RuntimeException($errorMsg);
        }

        return new ZetikHttpResponse($statusCode, $responseBody, $responseHeaders);
    }

    /**
     * @param array<string, string> $headers
     */
    private function requestWithStreams(
        string $method,
        string $url,
        array $headers,
        ?string $body,
        float $timeoutSeconds,
        bool $verifyTls
    ): ZetikHttpResponse {
        $headerLines = [];
        foreach ($headers as $name => $value) {
            $headerLines[] = $name . ': ' . $value;
        }

        $httpOptions = [
            'method' => strtoupper($method),
            'header' => implode("\r\n", $headerLines),
            'timeout' => max(1.0, $timeoutSeconds),
            'ignore_errors' => true,
        ];
        if ($body !== null) {
            $httpOptions['content'] = $body;
        }

        $context = stream_context_create([
            'http' => $httpOptions,
            'ssl' => [
                'verify_peer' => $verifyTls,
                'verify_peer_name' => $verifyTls,
            ],
        ]);

        $stream = @fopen($url, 'rb', false, $context);
        if ($stream === false) {
            $message = error_get_last()['message'] ?? 'HTTP stream request failed';
            // PHP words it this way only once connected, when no status line came back.
            throw str_contains($message, 'HTTP request failed')
                ? new ZetikHttpNoReplyException($message)
                : new RuntimeException($message);
        }

        $raw = stream_get_contents($stream, self::MAX_RESPONSE_BYTES + 1);
        $meta = stream_get_meta_data($stream);
        fclose($stream);

        if ($raw === false || $meta['timed_out']) {
            throw new ZetikHttpNoReplyException('Failed to read the whole HTTP response body');
        }
        if (strlen($raw) > self::MAX_RESPONSE_BYTES) {
            throw new RuntimeException('Response body exceeded maximum allowed size (' . self::MAX_RESPONSE_BYTES . ' bytes)');
        }

        $statusCode = 0;
        $responseHeaders = [];
        $wrapperData = $meta['wrapper_data'] ?? [];
        if (is_array($wrapperData)) {
            foreach ($wrapperData as $line) {
                if (!is_string($line)) {
                    continue;
                }
                if (preg_match('/^HTTP\/\S+\s+(\d{3})\b/', $line, $m) === 1) {
                    $statusCode = (int) $m[1];
                } elseif (str_contains($line, ':')) {
                    [$k, $v] = explode(':', $line, 2);
                    $responseHeaders[strtolower(trim($k))] = trim($v);
                }
            }
        }

        return new ZetikHttpResponse($statusCode, $raw, $responseHeaders);
    }
}
