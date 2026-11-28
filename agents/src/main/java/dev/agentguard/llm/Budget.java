package dev.agentguard.llm;

import java.util.concurrent.locks.ReentrantLock;

/**
 * The spend cap of a real-LLM run (NFR-COST-02). Before each call the worst case (estimated input
 * plus the output-token limit) is reserved; a call that could take spending over the cap is
 * refused before anything is sent. Prices are per million tokens, configurable, and illustrative
 * (NFR-COST-03): the guard is only as good as they are. Money is counted in whole nano-dollars,
 * so ten reservations of $0.006 fit exactly into $0.06.
 */
public final class Budget {

    /** A reserved worst case, settled with the real token counts after the call. */
    public record Reservation(long nanoUsd) {}

    public static final class BudgetExceededException extends RuntimeException {
        BudgetExceededException(String message) {
            super(message);
        }
    }

    private final long capNano;
    private final long inNanoPerToken;
    private final long outNanoPerToken;
    private final ReentrantLock lock = new ReentrantLock();
    private long spentNano; // guarded by lock
    private long reservedNano; // guarded by lock

    public Budget(double capUsd, double priceInPerMTok, double priceOutPerMTok) {
        if (!(capUsd > 0) || priceInPerMTok < 0 || priceOutPerMTok < 0) {
            throw new IllegalArgumentException("need a budget > 0 and prices >= 0");
        }
        this.capNano = Math.round(capUsd * 1e9);
        // $ per million tokens = 1,000 nano-dollars per token per $.
        this.inNanoPerToken = Math.round(priceInPerMTok * 1000);
        this.outNanoPerToken = Math.round(priceOutPerMTok * 1000);
    }

    public double cost(long inputTokens, long outputTokens) {
        return nano(inputTokens, outputTokens) / 1e9;
    }

    private long nano(long inputTokens, long outputTokens) {
        return inputTokens * inNanoPerToken + outputTokens * outNanoPerToken;
    }

    public Reservation reserve(long maxInputTokens, long maxOutputTokens) {
        long worst = nano(maxInputTokens, maxOutputTokens);
        lock.lock();
        try {
            if (spentNano + reservedNano + worst > capNano) {
                throw new BudgetExceededException(String.format(
                        "budget $%.4f: spent $%.6f, reserved $%.6f; the next call could cost up to $%.6f",
                        capNano / 1e9, spentNano / 1e9, reservedNano / 1e9, worst / 1e9));
            }
            reservedNano += worst;
            return new Reservation(worst);
        } finally {
            lock.unlock();
        }
    }

    public void settle(Reservation r, long inputTokens, long outputTokens) {
        finish(r, nano(inputTokens, outputTokens));
    }

    /** A call that failed after sending: keep the whole reservation as spent (we may have been billed). */
    public void settleFailed(Reservation r) {
        finish(r, r.nanoUsd());
    }

    private void finish(Reservation r, long spent) {
        lock.lock();
        try {
            reservedNano -= r.nanoUsd();
            spentNano += spent;
        } finally {
            lock.unlock();
        }
    }

    public double spentUsd() {
        lock.lock();
        try {
            return spentNano / 1e9;
        } finally {
            lock.unlock();
        }
    }

    public double capUsd() {
        return capNano / 1e9;
    }
}
