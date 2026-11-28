package dev.agentguard.llm;

/** {@code --llm simulated|real}. Simulated is the default, so a default run makes no provider calls (NFR-COST-01). */
public enum LlmMode {
    SIMULATED("simulated"),
    REAL("real");

    public static final LlmMode DEFAULT = SIMULATED;

    private final String flag;

    LlmMode(String flag) {
        this.flag = flag;
    }

    public String flag() {
        return flag;
    }

    public static LlmMode fromFlag(String flag) {
        for (LlmMode mode : values()) {
            if (mode.flag.equals(flag)) {
                return mode;
            }
        }
        throw new IllegalArgumentException("--llm must be simulated or real, got " + flag);
    }

    public LlmClient client(TokenModel model, double timeScale) {
        return switch (this) {
            case SIMULATED -> new SimulatedLlm(model, timeScale);
            case REAL -> throw new UnsupportedOperationException(
                    "--llm real needs LangChainLlm (FR-A06, COULD), which is not built");
        };
    }
}
