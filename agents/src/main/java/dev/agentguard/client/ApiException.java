package dev.agentguard.client;

/**
 * A response the caller did not expect: any status other than the endpoint's success and its
 * expected outcomes. {@code code} is the §3.7 {@code error} field, {@code "unknown"} if the body
 * had none, or {@code "invalid_response"} if a success body could not be parsed.
 */
public final class ApiException extends RuntimeException {

    private final int status;
    private final String code;
    private final String body;

    public ApiException(int status, String code, String body) {
        super("HTTP " + status + " " + code + ": " + body);
        this.status = status;
        this.code = code;
        this.body = body;
    }

    public int status() {
        return status;
    }

    public String code() {
        return code;
    }

    public String body() {
        return body;
    }
}
