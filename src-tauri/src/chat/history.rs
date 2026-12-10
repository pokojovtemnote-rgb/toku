use super::{ChatRole, ChatTurn};

/// Merges adjacent user turns so strict chat templates always receive a
/// user/assistant alternation. Attachments keep their original order.
pub(super) fn normalize_turns(messages: &[ChatTurn]) -> Vec<ChatTurn> {
    let mut normalized: Vec<ChatTurn> = Vec::with_capacity(messages.len());
    for turn in messages {
        if turn.role == ChatRole::User {
            if let Some(last) = normalized
                .last_mut()
                .filter(|last| last.role == ChatRole::User)
            {
                if !last.content.is_empty() && !turn.content.is_empty() {
                    last.content.push_str("\n\n");
                }
                last.content.push_str(&turn.content);
                last.attachments.extend(turn.attachments.iter().cloned());
                continue;
            }
        }
        normalized.push(turn.clone());
    }
    normalized
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::chat::{ChatAttachment, ChatRole};

    fn turn(role: ChatRole, content: &str) -> ChatTurn {
        ChatTurn {
            role,
            content: content.into(),
            reasoning: None,
            attachments: Vec::new(),
        }
    }

    fn attachment(id: &str) -> ChatAttachment {
        ChatAttachment::Text {
            id: id.into(),
            mime: "text/plain".into(),
            name: format!("{id}.txt"),
            text: format!("text {id}"),
        }
    }

    #[test]
    fn consecutive_user_turns_are_merged_with_blank_line() {
        let normalized = normalize_turns(&[turn(ChatRole::User, "a"), turn(ChatRole::User, "b")]);
        assert_eq!(normalized.len(), 1);
        assert_eq!(normalized[0].role, ChatRole::User);
        assert_eq!(normalized[0].content, "a\n\nb");
    }

    #[test]
    fn merged_user_turns_concatenate_attachments_in_order() {
        let mut first = turn(ChatRole::User, "a");
        first.attachments.push(attachment("one"));
        let mut second = turn(ChatRole::User, "b");
        second.attachments.push(attachment("two"));
        let normalized = normalize_turns(&[first, second]);
        assert_eq!(normalized.len(), 1);
        assert_eq!(normalized[0].attachments.len(), 2);
        match (&normalized[0].attachments[0], &normalized[0].attachments[1]) {
            (ChatAttachment::Text { id: first, .. }, ChatAttachment::Text { id: second, .. }) => {
                assert_eq!((first.as_str(), second.as_str()), ("one", "two"));
            }
            _ => panic!("expected text attachments"),
        }
    }

    #[test]
    fn adjacent_users_after_an_assistant_are_merged() {
        let normalized = normalize_turns(&[
            turn(ChatRole::User, "a"),
            turn(ChatRole::Assistant, "b"),
            turn(ChatRole::User, "c"),
            turn(ChatRole::User, "d"),
        ]);
        let roles = normalized.iter().map(|turn| turn.role).collect::<Vec<_>>();
        assert_eq!(roles, [ChatRole::User, ChatRole::Assistant, ChatRole::User]);
        assert_eq!(normalized[2].content, "c\n\nd");
    }
}
