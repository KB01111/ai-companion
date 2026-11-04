import { expect, it } from "vitest";
import { conversation } from "../../../tests/fixtures";
import { conversationStore, putConversation, putConversations } from "./conversation-store";
import { forgetTemporaryChat } from "@/runtime/temporary-lifecycle";

it("late metadata cannot restore a closed temporary chat's private title", () => {
  const temporary = conversation({ id: "temporary-late-metadata", title: "Private prompt title" });
  conversationStore.set({});
  putConversation(temporary);
  forgetTemporaryChat(temporary.id);
  putConversation(temporary);
  putConversations([temporary]);
  expect(conversationStore.get()[temporary.id]).toBeUndefined();
});
