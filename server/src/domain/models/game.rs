// ============================================================================
// imports
// ============================================================================

use chrono::FixedOffset;
use chrono::NaiveDateTime;
use chrono::TimeZone;
use chrono::Timelike;
use serde::Deserialize;
use serde::Serialize;
use uuid::Uuid;

use super::DurationType;
use super::Phase;
use super::PhaseKind;
use super::Player;
use super::Power;
use super::ProgressMode;
use super::Regulation;

// ============================================================================
// definitions
// ============================================================================

///
/// 卓のステータスの列挙体
///
#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub(crate) enum GameStatus {
    Preparing,
    Ready,
    InProgress,
    Solo,
    Draw,
    Aborted,
    Closed,
}

///
/// 卓の構造体
///
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Game {
    pub uuid: Uuid,
    pub(crate) game_number: Option<i32>,
    pub(crate) keyword: Option<String>,
    pub(crate) regulation: Regulation,
    pub(crate) players: Vec<Player>,
    pub(crate) phases: Vec<Phase>,
    pub(crate) status: GameStatus,
    pub(crate) is_draw: bool,
    pub(crate) is_solo: bool,
    pub(crate) next_update_at: Option<NaiveDateTime>,
}

impl Game {
    /// 指定国が滅亡しているか（最新フェイズでユニットも補給都市も持たない）を返す
    ///
    /// 開戦前夜と感想戦では、どの国も滅亡していない扱いにする。
    pub(crate) fn is_power_eliminated(&self, power: Power) -> bool {
        let Some(latest) = self.phases.last() else {
            return false;
        };
        if matches!(latest.kind, PhaseKind::Ready(_) | PhaseKind::Debrief(_)) {
            return false;
        }
        latest.count_units(&power) == 0 && latest.count_supply_centers(&power) == 0
    }

    /// 現在フェイズからターン文字列を返す（例: ready, 1901s, 1901f, debrief）
    pub(crate) fn current_turn(&self) -> String {
        let Some(current_phase) = self.phases.last() else {
            return "ready".to_string();
        };

        match current_phase.kind {
            PhaseKind::Ready(_) => "ready".to_string(),
            PhaseKind::SpringMain(_) | PhaseKind::SpringRetreat(_) => format!("{}s", current_phase.year),
            PhaseKind::FallMain(_) | PhaseKind::FallRetreat(_) | PhaseKind::Adjustment(_) => {
                format!("{}f", current_phase.year)
            }
            PhaseKind::Debrief(_) => "debrief".to_string(),
        }
    }

    /// ターン文字列から日本語シーズン表記を返す（例: 1901s -> 1901 年春）
    pub(crate) fn season_label_from_turn(turn: &str) -> Option<String> {
        if turn.len() < 2 {
            return None;
        }

        let (year_text, suffix) = turn.split_at(turn.len() - 1);
        let year = year_text.parse::<i32>().ok()?;

        match suffix {
            "s" => Some(format!("{} 年春", year)),
            "f" => Some(format!("{} 年秋", year)),
            _ => None,
        }
    }

    /// 現在フェイズが季節フェイズなら日本語シーズン表記を返す
    pub(crate) fn current_season_label(&self) -> Option<String> {
        Self::season_label_from_turn(&self.current_turn())
    }

    ///
    /// 次回更新日時を JST の "YYYY-MM-DD HH:mm" 形式で返す
    ///
    /// 次回更新日時が無い場合は `None` を返す。
    ///
    pub(crate) fn next_update_at_jst(&self) -> Option<String> {
        let jst = FixedOffset::east_opt(9 * 60 * 60).expect("JST offset should be valid");
        self.next_update_at.map(|naive_utc| {
            chrono::DateTime::<chrono::Utc>::from_naive_utc_and_offset(naive_utc, chrono::Utc)
                .with_timezone(&jst)
                .format("%Y-%m-%d %H:%M")
                .to_string()
        })
    }

    ///
    /// 次のフェイズの更新予定日時を計算する
    ///
    pub(crate) fn calculate_next_update(&self, previous_next_update: NaiveDateTime, next_phase: &Phase) -> NaiveDateTime {
        if self.regulation.progress_mode == ProgressMode::Scheduled
            && self.regulation.duration_type == DurationType::Normal
            && Self::is_main_phase(next_phase)
        {
            return Self::next_day_at_first_period_hour(previous_next_update, self.regulation.first_period_hour);
        }

        let duration_minutes = if Self::is_debrief_phase(next_phase) {
            self.regulation.duration_type.debrief_phase_minutes()
        } else if Self::is_sub_phase(next_phase) {
            self.regulation.duration_type.sub_phase_minutes()
        } else {
            self.regulation.duration_type.main_phase_minutes()
        };

        let raw_next_update = previous_next_update + chrono::Duration::minutes(i64::from(duration_minutes));
        Self::ceil_to_5_minutes(raw_next_update)
    }

    ///
    /// 現在のフェイズの期限が `next_update` だったときの、その次のメインフェイズの期限を計算する
    ///
    /// - 撤退・調整フェイズは起きないものとして計算する。
    /// - 合意進行の卓は、合意が成立せず期限切れで進んだものとして計算する。
    /// - 開戦前夜なら 1901 年春のメインフェイズの期限を返す。
    /// - 感想戦（そのあとのフェイズがない）や撤退・調整フェイズ中は `None` を返す。
    ///
    pub(crate) fn calculate_following_main_update(&self, next_update: NaiveDateTime) -> Option<NaiveDateTime> {
        let current_phase = self.phases.last()?;
        let following_phase = match current_phase.kind {
            PhaseKind::Ready(_) | PhaseKind::FallMain(_) => Phase::new_spring_main(current_phase.year, current_phase.index),
            PhaseKind::SpringMain(_) => Phase::new_fall_main(current_phase.year, current_phase.index),
            PhaseKind::SpringRetreat(_) | PhaseKind::FallRetreat(_) | PhaseKind::Adjustment(_) | PhaseKind::Debrief(_) => {
                return None;
            }
        };
        Some(self.calculate_next_update(next_update, &following_phase))
    }

    /// 次のフェイズの更新予定日時を、前回の更新予定日時の翌日の first_period_hour 時に切り上げる
    fn next_day_at_first_period_hour(previous_next_update: NaiveDateTime, first_period_hour: u8) -> NaiveDateTime {
        let jst = FixedOffset::east_opt(9 * 60 * 60).expect("JST offset should be valid");
        let previous_jst =
            chrono::DateTime::<chrono::Utc>::from_naive_utc_and_offset(previous_next_update, chrono::Utc).with_timezone(&jst);

        let next_date = previous_jst
            .date_naive()
            .succ_opt()
            .expect("next day should exist for NaiveDate");

        jst.from_local_datetime(
            &next_date
                .and_hms_opt(u32::from(first_period_hour), 0, 0)
                .expect("first_period_hour is validated in Regulation::new"),
        )
        .single()
        .expect("JST local datetime should map uniquely")
        .with_timezone(&chrono::Utc)
        .naive_utc()
    }

    /// フェイズがサブフェイズ（メインフェイズ以外）かどうかを返す
    /// TODO: 削除可能
    fn is_sub_phase(phase: &Phase) -> bool {
        matches!(
            phase.kind,
            PhaseKind::SpringRetreat(_) | PhaseKind::FallRetreat(_) | PhaseKind::Adjustment(_)
        )
    }

    /// フェイズがメインフェイズかどうかを返す
    fn is_main_phase(phase: &Phase) -> bool {
        matches!(phase.kind, PhaseKind::SpringMain(_) | PhaseKind::FallMain(_))
    }

    /// フェイズが感想戦フェイズかどうかを返す
    fn is_debrief_phase(phase: &Phase) -> bool {
        matches!(phase.kind, PhaseKind::Debrief(_))
    }

    /// 分を 5 分単位に切り上げる
    fn ceil_to_5_minutes(dt: NaiveDateTime) -> NaiveDateTime {
        let truncated =
            dt - chrono::Duration::seconds(i64::from(dt.second())) - chrono::Duration::nanoseconds(i64::from(dt.nanosecond()));

        let minute_aligned = if dt.second() == 0 && dt.nanosecond() == 0 {
            truncated
        } else {
            truncated + chrono::Duration::minutes(1)
        };

        let remainder = minute_aligned.minute() % 5;
        if remainder == 0 {
            minute_aligned
        } else {
            minute_aligned + chrono::Duration::minutes(i64::from(5 - remainder))
        }
    }
}

// ============================================================================
// tests
// ============================================================================

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::FaceType;
    use crate::domain::Power;

    fn valid_date() -> chrono::NaiveDate {
        chrono::NaiveDate::from_ymd_opt(2026, 4, 19).expect("valid date")
    }

    fn sample_game(regulation: Regulation) -> Game {
        Game {
            uuid: Uuid::now_v7(),
            game_number: None,
            keyword: None,
            regulation,
            players: vec![Player {
                user_uuid: Uuid::now_v7(),
                power: Some(Power::France),
                is_accepting_draw: false,
                progress_consented: false,
                is_idle: false,
                is_owner: true,
                requested_power: Some(Power::France),
            }],
            phases: vec![Phase::new_ready()],
            status: GameStatus::Preparing,
            is_draw: false,
            is_solo: false,
            next_update_at: None,
        }
    }

    #[test]
    fn current_turn_returns_ready_and_debrief_literals() {
        let mut game = sample_game(
            Regulation::new(
                FaceType::Girls,
                ProgressMode::Scheduled,
                DurationType::Normal,
                valid_date(),
                21,
            )
            .expect("valid regulation"),
        );

        game.phases = vec![Phase::new_ready()];
        assert_eq!(game.current_turn(), "ready");

        game.phases = vec![Phase::new_debrief(1902, 10)];
        assert_eq!(game.current_turn(), "debrief");
    }

    #[test]
    fn current_season_label_maps_turn_suffix_to_japanese_season() {
        let mut game = sample_game(
            Regulation::new(
                FaceType::Girls,
                ProgressMode::Scheduled,
                DurationType::Normal,
                valid_date(),
                21,
            )
            .expect("valid regulation"),
        );

        game.phases = vec![Phase::new_spring_main(1900, 0)];
        assert_eq!(game.current_turn(), "1901s");
        assert_eq!(game.current_season_label(), Some("1901 年春".to_string()));

        game.phases = vec![Phase::new_fall_main(1902, 0)];
        assert_eq!(game.current_turn(), "1902f");
        assert_eq!(game.current_season_label(), Some("1902 年秋".to_string()));
    }

    #[test]
    fn calculate_next_update_sets_next_day_first_period_hour_for_scheduled_normal_main_phase() {
        let regulation = Regulation::new(
            FaceType::Girls,
            ProgressMode::Scheduled,
            DurationType::Normal,
            valid_date(),
            21,
        )
        .expect("valid regulation");
        let game = sample_game(regulation);
        let previous_next_update = chrono::NaiveDate::from_ymd_opt(2026, 4, 22)
            .expect("valid date")
            .and_hms_opt(14, 32, 0)
            .expect("valid datetime");

        let next_update = game.calculate_next_update(previous_next_update, &Phase::new_fall_main(1901, 1));

        assert_eq!(
            next_update,
            chrono::NaiveDate::from_ymd_opt(2026, 4, 23)
                .expect("valid date")
                .and_hms_opt(12, 0, 0)
                .expect("valid datetime")
        );
    }

    #[test]
    fn calculate_next_update_uses_sub_phase_duration_for_scheduled_normal_sub_phase() {
        let regulation = Regulation::new(
            FaceType::Girls,
            ProgressMode::Scheduled,
            DurationType::Normal,
            valid_date(),
            21,
        )
        .expect("valid regulation");
        let game = sample_game(regulation);
        let previous_next_update = chrono::NaiveDate::from_ymd_opt(2026, 4, 22)
            .expect("valid date")
            .and_hms_opt(14, 32, 0)
            .expect("valid datetime");

        let next_update = game.calculate_next_update(previous_next_update, &Phase::new_fall_retreat(1901, 1));

        assert_eq!(
            next_update,
            chrono::NaiveDate::from_ymd_opt(2026, 4, 22)
                .expect("valid date")
                .and_hms_opt(14, 50, 0)
                .expect("valid datetime")
        );
    }

    #[test]
    fn calculate_next_update_uses_24_hours_for_debrief_even_on_short_duration() {
        let regulation = Regulation::new(
            FaceType::Girls,
            ProgressMode::Scheduled,
            DurationType::Short,
            valid_date(),
            21,
        )
        .expect("valid regulation");
        let game = sample_game(regulation);
        let previous_next_update = chrono::NaiveDate::from_ymd_opt(2026, 4, 22)
            .expect("valid date")
            .and_hms_opt(14, 32, 0)
            .expect("valid datetime");

        let next_update = game.calculate_next_update(previous_next_update, &Phase::new_debrief(1901, 1));

        assert_eq!(
            next_update,
            chrono::NaiveDate::from_ymd_opt(2026, 4, 23)
                .expect("valid date")
                .and_hms_opt(14, 35, 0)
                .expect("valid datetime")
        );
    }

    fn regulation_of(progress_mode: ProgressMode, duration_type: DurationType) -> Regulation {
        Regulation::new(FaceType::Girls, progress_mode, duration_type, valid_date(), 21).expect("valid regulation")
    }

    fn utc(y: i32, m: u32, d: u32, h: u32, min: u32) -> NaiveDateTime {
        chrono::NaiveDate::from_ymd_opt(y, m, d)
            .expect("valid date")
            .and_hms_opt(h, min, 0)
            .expect("valid datetime")
    }

    #[test]
    fn calculate_following_main_update_uses_next_day_first_period_hour_for_scheduled_normal() {
        let mut game = sample_game(regulation_of(ProgressMode::Scheduled, DurationType::Normal));
        game.phases = vec![Phase::new_spring_main(1900, 0)];

        // 2026-04-22 21:30 JST（12:30 UTC）→ 翌日 2026-04-23 21:00 JST（12:00 UTC）
        let following = game.calculate_following_main_update(utc(2026, 4, 22, 12, 30));

        assert_eq!(following, Some(utc(2026, 4, 23, 12, 0)));
    }

    #[test]
    fn calculate_following_main_update_uses_24_hours_for_consensus_normal() {
        let mut game = sample_game(regulation_of(ProgressMode::Consensus, DurationType::Normal));
        game.phases = vec![Phase::new_fall_main(1901, 1)];

        let following = game.calculate_following_main_update(utc(2026, 4, 22, 12, 30));

        assert_eq!(following, Some(utc(2026, 4, 23, 12, 30)));
    }

    #[test]
    fn calculate_following_main_update_uses_30_minutes_for_short() {
        let mut game = sample_game(regulation_of(ProgressMode::Scheduled, DurationType::Short));
        game.phases = vec![Phase::new_spring_main(1900, 0)];

        let following = game.calculate_following_main_update(utc(2026, 4, 22, 12, 30));

        assert_eq!(following, Some(utc(2026, 4, 22, 13, 0)));
    }

    #[test]
    fn calculate_following_main_update_returns_spring_1901_deadline_on_ready() {
        let game = sample_game(regulation_of(ProgressMode::Scheduled, DurationType::Normal));

        let following = game.calculate_following_main_update(utc(2026, 4, 22, 12, 30));

        assert_eq!(following, Some(utc(2026, 4, 23, 12, 0)));
    }

    #[test]
    fn calculate_following_main_update_returns_none_on_debrief_and_sub_phases() {
        let mut game = sample_game(regulation_of(ProgressMode::Scheduled, DurationType::Normal));

        game.phases = vec![Phase::new_debrief(1901, 1)];
        assert_eq!(game.calculate_following_main_update(utc(2026, 4, 22, 12, 30)), None);

        game.phases = vec![Phase::new_spring_retreat(1901, 1)];
        assert_eq!(game.calculate_following_main_update(utc(2026, 4, 22, 12, 30)), None);
    }
}
