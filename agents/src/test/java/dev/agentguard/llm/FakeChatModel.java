package dev.agentguard.llm;

import dev.langchain4j.data.message.AiMessage;
import dev.langchain4j.data.message.UserMessage;
import dev.langchain4j.model.chat.ChatModel;
import dev.langchain4j.model.chat.request.ChatRequest;
import dev.langchain4j.model.chat.response.ChatResponse;
import dev.langchain4j.model.output.TokenUsage;
import java.util.List;
import java.util.concurrent.CopyOnWriteArrayList;
import java.util.function.Function;

/** A {@link ChatModel} that answers from a function and records every prompt: no network. */
final class FakeChatModel implements ChatModel {

    record Reply(String text, int inputTokens, int outputTokens) {}

    final List<String> prompts = new CopyOnWriteArrayList<>();
    final List<Integer> maxOutputTokens = new CopyOnWriteArrayList<>();
    private final Function<String, Reply> answer;

    FakeChatModel(Function<String, Reply> answer) {
        this.answer = answer;
    }

    @Override
    public ChatResponse doChat(ChatRequest request) {
        String prompt = ((UserMessage) request.messages().getFirst()).singleText();
        prompts.add(prompt);
        maxOutputTokens.add(request.maxOutputTokens());
        Reply r = answer.apply(prompt);
        return ChatResponse.builder()
                .aiMessage(AiMessage.from(r.text()))
                .tokenUsage(new TokenUsage(r.inputTokens(), r.outputTokens()))
                .build();
    }
}
