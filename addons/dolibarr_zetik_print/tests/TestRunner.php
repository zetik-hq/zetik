<?php
/* Copyright (C) 2026 Zetik Contributors
 *
 * SPDX-License-Identifier: GPL-3.0-or-later
 *
 * Zero-dependency pure-PHP test runner for addons/dolibarr_zetik_print.
 */

declare(strict_types=1);

final class ZetikAssertionException extends RuntimeException
{
}

final class ZetikTestRunner
{
    /** @var array<int, array{name: string, fn: callable}> */
    private array $tests = [];

    public function test(string $name, callable $fn): void
    {
        $this->tests[] = ['name' => $name, 'fn' => $fn];
    }

    public static function assertSame(mixed $expected, mixed $actual, string $message = ''): void
    {
        if ($expected !== $actual) {
            $detail = sprintf(
                "Expected %s, got %s",
                var_export($expected, true),
                var_export($actual, true)
            );
            throw new ZetikAssertionException($message !== '' ? "$message: $detail" : $detail);
        }
    }

    public static function assertTrue(bool $condition, string $message = 'Expected true'): void
    {
        if (!$condition) {
            throw new ZetikAssertionException($message);
        }
    }

    public static function assertFalse(bool $condition, string $message = 'Expected false'): void
    {
        if ($condition) {
            throw new ZetikAssertionException($message);
        }
    }

    public static function assertContains(string $needle, string $haystack, string $message = ''): void
    {
        if (!str_contains($haystack, $needle)) {
            $detail = sprintf("Expected string to contain %s, got %s", var_export($needle, true), var_export($haystack, true));
            throw new ZetikAssertionException($message !== '' ? "$message: $detail" : $detail);
        }
    }

    public static function assertNotContains(string $needle, string $haystack, string $message = ''): void
    {
        if (str_contains($haystack, $needle)) {
            $detail = sprintf("Expected string NOT to contain %s", var_export($needle, true));
            throw new ZetikAssertionException($message !== '' ? "$message: $detail" : $detail);
        }
    }

    /**
     * @param class-string<Throwable> $expectedClass
     */
    public static function assertThrows(string $expectedClass, callable $fn, ?string $expectedSubstring = null): void
    {
        try {
            $fn();
        } catch (Throwable $err) {
            if (!($err instanceof $expectedClass)) {
                throw new ZetikAssertionException(sprintf(
                    "Expected exception %s, got %s: %s",
                    $expectedClass,
                    get_class($err),
                    $err->getMessage()
                ));
            }
            if ($expectedSubstring !== null && !str_contains($err->getMessage(), $expectedSubstring)) {
                throw new ZetikAssertionException(sprintf(
                    "Expected exception message to contain %s, got %s",
                    var_export($expectedSubstring, true),
                    var_export($err->getMessage(), true)
                ));
            }
            return;
        }
        throw new ZetikAssertionException(sprintf("Expected exception %s, but no exception was thrown", $expectedClass));
    }

    public function run(): int
    {
        $passed = 0;
        $failed = 0;
        foreach ($this->tests as $entry) {
            try {
                ($entry['fn'])();
                $passed++;
                echo "  PASS  {$entry['name']}\n";
            } catch (Throwable $err) {
                $failed++;
                fwrite(STDERR, "  FAIL  {$entry['name']}: {$err->getMessage()}\n");
            }
        }
        echo sprintf("\nDolibarr addon tests: %d passed, %d failed\n", $passed, $failed);
        return $failed === 0 ? 0 : 1;
    }
}
