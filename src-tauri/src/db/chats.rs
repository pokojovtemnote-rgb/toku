use rusqlite::{params, Connection, OptionalExtension, Row};
use uuid::Uuid;

use super::{now_ms, Db};
use crate::chat::{
    ChatMessage, ChatRole, ChatStreamResult, ChatTurn, ConversationDetail, ConversationSummary,
};
use crate::error::{AppError, AppResult};

const SUMMARY: &str = "SELECT id, title, created_at_ms, updated_at_ms,
    (SELECT COUNT(*) FROM messages WHERE conversation_id = conversations.id)
    FROM conversations";

fn row_summary(row: &Row<'_>) -> rusqlite::Result<ConversationSummary> {
    Ok(ConversationSummary {
        id: row.get(0)?,
        title: row.get(1)?,
        created_at_ms: row.get(2)?,
        updated_at_ms: row.get(3)?,
        message_count: row.get(4)?,
    })
}

fn row_message(row: &Row<'_>) -> rusqlite::Result<ChatMessage> {
    let role = match row.get::<_, String>(2)?.as_str() {
        "user" => ChatRole::User,
        "assistant" => ChatRole::Assistant,
        _ => ChatRole::System,
    };
    Ok(ChatMessage {
        id: row.get(0)?,
        conversation_id: row.get(1)?,
        role,
        content: row.get(3)?,
        reasoning: row.get(4)?,
        model_label: row.get(5)?,
        provider_id: row.get(6)?,
        ttft_ms: row.get(7)?,
        tok_per_sec: row.get(8)?,
        prompt_tokens: row.get(9)?,
        completion_tokens: row.get(10)?,
        attachments: super::json_column(row, 11)?,
        created_at_ms: row.get(12)?,
        tool_steps: super::json_column_opt(row, 13)?,
    })
}

fn chat_missing() -> AppError {
    AppError::new("chat_not_found", "Conversation does not exist", false)
}

fn summary(connection: &Connection, id: &str) -> AppResult<ConversationSummary> {
    connection
        .query_row(&format!("{SUMMARY} WHERE id = ?1"), [id], row_summary)
        .optional()?
        .ok_or_else(chat_missing)
}

fn next_updated_at(connection: &Connection) -> AppResult<i64> {
    // Keep insertion/activity ordering even when two operations share a clock tick.
    Ok(connection.query_row(
        "SELECT MAX(?1, COALESCE(MAX(updated_at_ms) + 1, ?1)) FROM conversations",
        [now_ms()],
        |row| row.get(0),
    )?)
}

impl Db {
    pub(crate) fn chats(&self) -> AppResult<Vec<ConversationSummary>> {
        let connection = self.lock()?;
        let mut query = connection.prepare(&format!(
            "{SUMMARY} ORDER BY updated_at_ms DESC, rowid DESC"
        ))?;
        let rows = query
            .query_map([], row_summary)?
            .collect::<rusqlite::Result<_>>()?;
        Ok(rows)
    }

    pub(crate) fn chat(&self, id: &str) -> AppResult<ConversationDetail> {
        let connection = self.lock()?;
        let summary = summary(&connection, id)?;
        let mut query = connection.prepare(
            "SELECT id, conversation_id, role, content, reasoning, model_label, provider_id, ttft_ms,
             tok_per_sec, prompt_tokens, completion_tokens, attachments, created_at_ms, tool_steps
             FROM messages WHERE conversation_id = ?1 ORDER BY created_at_ms, rowid",
        )?;
        let messages = query
            .query_map([id], row_message)?
            .collect::<rusqlite::Result<_>>()?;
        Ok(ConversationDetail { summary, messages })
    }

    pub(crate) fn rename_chat(&self, id: &str, title: &str) -> AppResult<()> {
        let title = title.trim();
        if title.is_empty() {
            return Err(AppError::new(
                "chat_invalid",
                "Enter a conversation title",
                false,
            ));
        }
        let connection = self.lock()?;
        if connection.execute(
            "UPDATE conversations SET title = ?2, updated_at_ms = ?3 WHERE id = ?1",
            params![id, title, next_updated_at(&connection)?],
        )? == 0
        {
            return Err(chat_missing());
        }
        Ok(())
    }

    pub(crate) fn delete_chat(&self, id: &str) -> AppResult<()> {
        self.lock()?
            .execute("DELETE FROM conversations WHERE id = ?1", [id])?;
        Ok(())
    }

    pub(crate) fn delete_message(&self, id: &str) -> AppResult<()> {
        self.lock()?
            .execute("DELETE FROM messages WHERE id = ?1", [id])?;
        Ok(())
    }

    pub(crate) fn start_chat(
        &self,
        conversation_id: Option<&str>,
        turns: &[ChatTurn],
    ) -> AppResult<(ChatStreamResult, String, ChatMessage)> {
        let mut users = turns.iter().filter(|turn| turn.role == ChatRole::User);
        let first = users
            .next()
            .ok_or_else(|| AppError::new("chat_invalid", "A user message is required", false))?;
        let mut last = first;
        let mut user_count = 1i64;
        for user in users {
            last = user;
            user_count += 1;
        }
        let attachments = serde_json::to_string(&last.attachments)
            .map_err(|_| AppError::internal("Cannot encode attachments"))?;

        let mut connection = self.lock()?;
        let tx = connection.transaction()?;
        let now = next_updated_at(&tx)?;
        let id = if let Some(id) = conversation_id {
            summary(&tx, id)?;
            id.to_owned()
        } else {
            let id = Uuid::new_v4().to_string();
            let mut title: String = first.content.trim().chars().take(48).collect();
            if title.is_empty() {
                title = "New chat".into();
            }
            tx.execute(
                "INSERT INTO conversations (id, title, created_at_ms, updated_at_ms) VALUES (?1, ?2, ?3, ?3)",
                params![id, title, now],
            )?;
            id
        };
        let prior: Option<String> = tx.query_row(
            "SELECT id FROM messages WHERE conversation_id = ?1 AND role = 'user' AND content = ?2
             AND attachments = ?3 AND id = (
               SELECT id FROM messages WHERE conversation_id = ?1 AND role = 'user' ORDER BY created_at_ms DESC, rowid DESC LIMIT 1
             ) AND ?4 = (SELECT COUNT(*) FROM messages WHERE conversation_id = ?1 AND role = 'user')",
            params![id, last.content, attachments, user_count], |row| row.get(0),
        ).optional()?;
        let user_id = if let Some(prior) = prior {
            prior
        } else {
            let user_id = Uuid::new_v4().to_string();
            tx.execute(
                "INSERT INTO messages (id, conversation_id, role, content, reasoning, attachments, created_at_ms)
                 VALUES (?1, ?2, 'user', ?3, ?4, ?5, ?6)",
                params![user_id, id, last.content, last.reasoning, attachments, now],
            )?;
            user_id
        };
        let assistant = ChatMessage {
            id: Uuid::new_v4().to_string(),
            conversation_id: id.clone(),
            role: ChatRole::Assistant,
            content: String::new(),
            reasoning: None,
            model_label: None,
            provider_id: None,
            ttft_ms: None,
            tok_per_sec: None,
            prompt_tokens: None,
            completion_tokens: None,
            attachments: Vec::new(),
            tool_steps: None,
            created_at_ms: now,
        };
        tx.execute(
            "INSERT INTO messages (id, conversation_id, role, content, attachments, created_at_ms)
             VALUES (?1, ?2, 'assistant', '', '[]', ?3)",
            params![assistant.id, id, now],
        )?;
        tx.execute(
            "UPDATE conversations SET updated_at_ms = ?2 WHERE id = ?1",
            params![id, now],
        )?;
        tx.commit()?;
        Ok((
            ChatStreamResult {
                conversation_id: id,
                assistant_message_id: assistant.id.clone(),
            },
            user_id,
            assistant,
        ))
    }

    pub(crate) fn edit_message(
        &self,
        conversation_id: &str,
        message_id: &str,
        content: &str,
    ) -> AppResult<ConversationDetail> {
        let content = content.trim();
        if content.is_empty() {
            return Err(AppError::new(
                "chat_invalid",
                "Enter a message before sending",
                false,
            ));
        }
        if content.len() > 64 * 1024 {
            return Err(AppError::new(
                "chat_invalid",
                "The edited message is too long",
                false,
            ));
        }
        {
            let mut connection = self.lock()?;
            let tx = connection.transaction()?;
            let row: Option<(i64, String)> = tx
                .query_row(
                    "SELECT rowid, role FROM messages WHERE id = ?1 AND conversation_id = ?2",
                    params![message_id, conversation_id],
                    |row| Ok((row.get(0)?, row.get(1)?)),
                )
                .optional()?;
            let (rowid, role) = row.ok_or_else(chat_missing)?;
            if role != "user" {
                return Err(AppError::new(
                    "chat_invalid",
                    "Only user messages can be edited",
                    false,
                ));
            }
            let first_user: i64 = tx.query_row(
                "SELECT rowid FROM messages WHERE conversation_id = ?1 AND role = 'user'
                 ORDER BY created_at_ms, rowid LIMIT 1",
                [conversation_id],
                |row| row.get(0),
            )?;
            tx.execute(
                "UPDATE messages SET content = ?2 WHERE id = ?1",
                params![message_id, content],
            )?;
            tx.execute(
                "DELETE FROM messages WHERE conversation_id = ?1 AND rowid > ?2",
                params![conversation_id, rowid],
            )?;
            if rowid == first_user {
                let title: String = content.chars().take(48).collect();
                tx.execute(
                    "UPDATE conversations SET title = ?2, updated_at_ms = ?3 WHERE id = ?1",
                    params![conversation_id, title, next_updated_at(&tx)?],
                )?;
            } else {
                tx.execute(
                    "UPDATE conversations SET updated_at_ms = ?2 WHERE id = ?1",
                    params![conversation_id, next_updated_at(&tx)?],
                )?;
            }
            tx.commit()?;
        }
        self.chat(conversation_id)
    }

    pub(crate) fn finish_chat(&self, message: &ChatMessage) -> AppResult<ConversationSummary> {
        let mut connection = self.lock()?;
        let tx = connection.transaction()?;
        if tx.execute(
            "UPDATE messages SET content=?2, reasoning=?3, model_label=?4, provider_id=?5,
             ttft_ms=?6, tok_per_sec=?7, prompt_tokens=?8, completion_tokens=?9, tool_steps=?10 WHERE id=?1",
            params![
                message.id,
                message.content,
                message.reasoning,
                message.model_label,
                message.provider_id,
                message.ttft_ms,
                message.tok_per_sec,
                message.prompt_tokens,
                message.completion_tokens,
                message.tool_steps
            ],
        )? == 0
        {
            return Err(chat_missing());
        }
        let id = &message.conversation_id;
        tx.execute(
            "UPDATE conversations SET updated_at_ms = ?2 WHERE id = ?1",
            params![id, next_updated_at(&tx)?],
        )?;
        let conversation = summary(&tx, id)?;
        tx.commit()?;
        Ok(conversation)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn turn(content: &str) -> ChatTurn {
        ChatTurn {
            role: ChatRole::User,
            content: content.into(),
            reasoning: None,
            attachments: Vec::new(),
        }
    }

    #[test]
    fn chat_history_orders_counts_renames_and_cascades() {
        let db = Db::open(std::path::Path::new(":memory:")).unwrap();
        let (first, original_user, mut assistant) =
            db.start_chat(None, &[turn("first message")]).unwrap();
        assistant.content = "reply".into();
        db.finish_chat(&assistant).unwrap();
        let (second, _, _) = db.start_chat(None, &[turn("newer chat")]).unwrap();
        let list = db.chats().unwrap();
        assert_eq!(list[0].id, second.conversation_id);
        assert_eq!(list[1].title, "first message");
        assert_eq!(list[1].message_count, 2);

        let (_, retry_user, _) = db
            .start_chat(Some(&first.conversation_id), &[turn("first message")])
            .unwrap();
        assert_eq!(retry_user, original_user);
        let (_, repeated_user, _) = db
            .start_chat(
                Some(&first.conversation_id),
                &[turn("first message"), turn("first message")],
            )
            .unwrap();
        assert_ne!(repeated_user, original_user);
        db.rename_chat(&first.conversation_id, "Renamed").unwrap();
        let detail = db.chat(&first.conversation_id).unwrap();
        assert_eq!(detail.summary.title, "Renamed");
        assert_eq!(detail.summary.message_count, 5);
        assert_eq!(detail.messages[1].content, "reply");
        assert_eq!(db.chats().unwrap()[0].id, first.conversation_id);

        db.delete_chat(&first.conversation_id).unwrap();
        assert_eq!(
            db.chat(&first.conversation_id).err().unwrap().code,
            "chat_not_found"
        );
        let rows: i64 = db
            .lock()
            .unwrap()
            .query_row(
                "SELECT COUNT(*) FROM messages WHERE conversation_id=?1",
                [&first.conversation_id],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(rows, 0);
    }

    #[test]
    fn delete_message_removes_only_the_requested_row() {
        let db = Db::open(std::path::Path::new(":memory:")).unwrap();
        let (chat, user_id, assistant) = db.start_chat(None, &[turn("hello")]).unwrap();
        db.delete_message(&assistant.id).unwrap();
        let detail = db.chat(&chat.conversation_id).unwrap();
        assert_eq!(detail.summary.message_count, 1);
        assert_eq!(detail.messages.len(), 1);
        assert_eq!(detail.messages[0].id, user_id);
        db.delete_message(&assistant.id).unwrap();
        assert_eq!(db.chat(&chat.conversation_id).unwrap().messages.len(), 1);
    }

    #[test]
    fn edit_message_truncates_following_turns_and_rejects_non_user_messages() {
        let db = Db::open(std::path::Path::new(":memory:")).unwrap();
        let (first, original_user, mut assistant) =
            db.start_chat(None, &[turn("first message")]).unwrap();
        assistant.content = "reply".into();
        db.finish_chat(&assistant).unwrap();
        let (_, second_user, _) = db
            .start_chat(
                Some(&first.conversation_id),
                &[turn("first message"), turn("second message")],
            )
            .unwrap();
        assert_ne!(original_user, second_user);

        let detail = db
            .edit_message(&first.conversation_id, &original_user, "edited claim")
            .unwrap();
        assert_eq!(detail.messages.len(), 1);
        assert_eq!(detail.messages[0].content, "edited claim");
        assert_eq!(detail.summary.title, "edited claim");
        assert_eq!(detail.summary.message_count, 1);

        assert_eq!(
            db.edit_message(&first.conversation_id, &assistant.id, "nope")
                .err()
                .unwrap()
                .code,
            "chat_not_found"
        );
        assert_eq!(
            db.edit_message(&first.conversation_id, &original_user, "   ")
                .err()
                .unwrap()
                .code,
            "chat_invalid"
        );
    }
}
