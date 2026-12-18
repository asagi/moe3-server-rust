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

impl GameStatus {
    /// 卓が終わっている（感想戦中かクローズ済み）かどうかを返す
    pub(crate) fn is_ended(self) -> bool {
        matches!(self, Self::Solo | Self::Draw | Self::Closed)
    }

    ///
    /// 終わった卓の勝敗（`Solo` か `Draw`）を返す
    ///
    /// 感想戦中（`Solo` / `Draw`）はステータスそのもの、クローズ済みは勝敗のフラグから求める。
    /// 感想戦中・クローズ済み以外と、勝敗のフラグがないクローズ済みは `None` を返す。
    ///
    pub(crate) fn result(self, is_solo: bool, is_draw: bool) -> Option<Self> {
        match self {
            Self::Solo | Self::Draw => Some(self),
            Self::Closed if is_solo => Some(Self::Solo),
            Self::Closed if is_draw => Some(Self::Draw),
            _ => None,
        }
    }
}

///
/// 卓の構造体
///
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Game {
    pub uuid: Uuid,
    pub(crate) game_number: Option<i32>,
    pub(crate) keyword: Option<String>,
    /// 卓主が書く募集情報のコメント。未記入は `None`
    ///
    /// `GameRepository::update` では保存しない。書き換えは `GameRepository::update_comment` で行う。
    pub(crate) comment: Option<String>,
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
        latest.is_eliminated(&power)
    }

    /// 現在フェイズからターン文字列を返す（例: ready, 1901s, 1901f, debrief）
    pub(crate) fn current_turn(&self) -> String {
        let Some(current_phase) = self.phases.last() else {
            return "ready".to_string();
        };

        Self::turn_of_phase(current_phase)
    }

    /// フェイズからターン文字列を返す（例: ready, 1901s, 1901f, debrief）
    fn turn_of_phase(phase: &Phase) -> String {
        match phase.kind {
            PhaseKind::Ready(_) => "ready".to_string(),
            PhaseKind::SpringMain(_) | PhaseKind::SpringRetreat(_) => format!("{}s", phase.year),
            PhaseKind::FallMain(_) | PhaseKind::FallRetreat(_) | PhaseKind::Adjustment(_) => {
                format!("{}f", phase.year)
            }
            PhaseKind::Debrief(_) => "debrief".to_string(),
        }
    }

    ///
    /// 終わった卓の勝敗（`Solo` か `Draw`）を返す
    ///
    /// 感想戦中の卓はステータスそのもの、クローズ済みの卓は保存している勝敗のフラグから求める。
    /// 感想戦中・クローズ済み以外の卓と、勝敗のフラグがない卓は `None` を返す。
    ///
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn result(&self) -> Option<GameStatus> {
        self.status.result(self.is_solo, self.is_draw)
    }

    ///
    /// 終わった卓の最後に遊んだシーズン（感想戦の直前のフェイズのシーズン）を日本語表記で返す
    ///
    /// 感想戦中・クローズ済み以外の卓は `None` を返す。
    ///
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn final_season_label(&self) -> Option<String> {
        if !self.status.is_ended() {
            return None;
        }
        let final_phase = self
            .phases
            .iter()
            .rev()
            .find(|phase| !matches!(phase.kind, PhaseKind::Debrief(_)))?;
        Self::season_label_from_turn(&Self::turn_of_phase(final_phase))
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
            // 撤退・調整は連続しても最大 2 フェイズ
            let max_sub_phases_minutes = 2 * i64::from(self.regulation.duration_type.sub_phase_minutes());
            return Self::next_day_at_daily_update_time(
                previous_next_update,
                self.regulation.daily_update_time,
                chrono::Duration::minutes(max_sub_phases_minutes),
            );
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

    ///
    /// 通常・定時進行の卓のメインフェイズで、次回更新時刻の時:分（JST）を毎日の更新時刻として引き継ぐ
    ///
    /// 時:分が今の毎日の更新時刻と違ったときだけ書き換えて `true` を返す。
    /// 対象外の卓・フェイズ（短期・合意進行・撤退・調整・感想戦など）では何もせずに `false` を返す。
    ///
    pub(crate) fn carry_daily_update_time(&mut self, next_update: NaiveDateTime) -> bool {
        let is_target = self.regulation.progress_mode == ProgressMode::Scheduled
            && self.regulation.duration_type == DurationType::Normal
            && self.phases.last().is_some_and(Self::is_main_phase);
        if !is_target {
            return false;
        }

        let jst = FixedOffset::east_opt(9 * 60 * 60).expect("JST offset should be valid");
        let time_jst = chrono::DateTime::<chrono::Utc>::from_naive_utc_and_offset(next_update, chrono::Utc)
            .with_timezone(&jst)
            .time()
            .with_second(0)
            .and_then(|time| time.with_nanosecond(0))
            .expect("zero seconds should be valid");
        if time_jst == self.regulation.daily_update_time {
            return false;
        }

        self.regulation.daily_update_time = time_jst;
        true
    }

    /// 毎日の更新時刻を JST の "HH:mm" 形式で返す
    pub(crate) fn daily_update_time_jst(&self) -> String {
        self.regulation.daily_update_time.format("%H:%M").to_string()
    }

    ///
    /// 次のフェイズの更新予定日時を、前回の更新予定日時の翌日の毎日の更新時刻（JST）に切り上げる
    ///
    /// 前回の更新予定日時が毎日の更新時刻から `sub_phases_margin` 以内のあと（撤退・調整の期限）なら、
    /// 毎日の更新時刻まで戻した日付を基準にする。毎日の更新時刻が 23:45 のように日付の変わり目に近いとき、
    /// 撤退・調整で日付をまたいでもメインフェイズが 1 日ずれないようにするため。
    ///
    fn next_day_at_daily_update_time(
        previous_next_update: NaiveDateTime,
        daily_update_time: chrono::NaiveTime,
        sub_phases_margin: chrono::Duration,
    ) -> NaiveDateTime {
        let jst = FixedOffset::east_opt(9 * 60 * 60).expect("JST offset should be valid");
        let previous_jst = chrono::DateTime::<chrono::Utc>::from_naive_utc_and_offset(previous_next_update, chrono::Utc)
            .with_timezone(&jst)
            .naive_local();

        let mut since_daily_update = previous_jst.time().signed_duration_since(daily_update_time);
        if since_daily_update < chrono::Duration::zero() {
            since_daily_update += chrono::Duration::days(1);
        }
        let base_jst = if since_daily_update <= sub_phases_margin {
            previous_jst - since_daily_update
        } else {
            previous_jst
        };

        let next_date = base_jst.date().succ_opt().expect("next day should exist for NaiveDate");

        jst.from_local_datetime(&next_date.and_time(daily_update_time))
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
            comment: None,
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

    fn normal_regulation() -> Regulation {
        Regulation::new(
            FaceType::Girls,
            ProgressMode::Scheduled,
            DurationType::Normal,
            valid_date(),
            21,
        )
        .expect("valid regulation")
    }

    /// 進行中の卓は勝敗も最終シーズンも返さない
    #[test]
    fn result_and_final_season_label_are_none_for_in_progress_game() {
        let mut game = sample_game(normal_regulation());
        game.status = GameStatus::InProgress;
        game.phases = vec![Phase::new_ready(), Phase::new_spring_main(1901, 1)];

        assert_eq!(game.result(), None);
        assert_eq!(game.final_season_label(), None);
    }

    /// 感想戦中の卓はステータスを勝敗とし、感想戦の直前のシーズンを返す
    #[test]
    fn result_and_final_season_label_for_debrief_game() {
        let mut game = sample_game(normal_regulation());
        game.phases = vec![Phase::new_fall_main(1905, 9), Phase::new_debrief(1905, 10)];

        game.status = GameStatus::Solo;
        assert_eq!(game.result(), Some(GameStatus::Solo));
        assert_eq!(game.final_season_label(), Some("1905 年秋".to_string()));

        game.status = GameStatus::Draw;
        assert_eq!(game.result(), Some(GameStatus::Draw));
    }

    /// クローズ済みの卓は勝敗のフラグから勝敗を返す
    #[test]
    fn result_for_closed_game_uses_flags() {
        let mut game = sample_game(normal_regulation());
        game.status = GameStatus::Closed;
        game.phases = vec![Phase::new_spring_retreat(1904, 8), Phase::new_debrief(1904, 9)];

        game.is_solo = true;
        assert_eq!(game.result(), Some(GameStatus::Solo));

        game.is_solo = false;
        game.is_draw = true;
        assert_eq!(game.result(), Some(GameStatus::Draw));

        game.is_draw = false;
        assert_eq!(game.result(), None);

        assert_eq!(game.final_season_label(), Some("1904 年春".to_string()));
    }

    /// 中止の卓は勝敗も最終シーズンも返さない
    #[test]
    fn result_and_final_season_label_are_none_for_aborted_game() {
        let mut game = sample_game(normal_regulation());
        game.status = GameStatus::Aborted;
        game.is_draw = true;

        assert_eq!(game.result(), None);
        assert_eq!(game.final_season_label(), None);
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

    /// 開始時の更新時刻が 0 時の通常・定時進行の卓で、毎日の更新時刻だけを `h:m`（JST）にする
    fn scheduled_normal_game_with_daily_update_time(h: u32, m: u32) -> Game {
        let mut regulation = Regulation::new(
            FaceType::Girls,
            ProgressMode::Scheduled,
            DurationType::Normal,
            valid_date(),
            0,
        )
        .expect("valid");
        regulation.daily_update_time = chrono::NaiveTime::from_hms_opt(h, m, 0).expect("valid time");
        sample_game(regulation)
    }

    #[test]
    fn calculate_next_update_uses_daily_update_time_minutes_for_main_phase_even_after_sub_phases() {
        let game = scheduled_normal_game_with_daily_update_time(21, 30);

        // 春撤退（2026-04-22 21:45 JST = 12:45 UTC）→ 秋メインは翌日 21:30 JST
        assert_eq!(
            game.calculate_next_update(utc(2026, 4, 22, 12, 45), &Phase::new_fall_main(1901, 2)),
            utc(2026, 4, 23, 12, 30)
        );
        // 調整（2026-04-22 22:00 JST = 13:00 UTC）→ 春メインは翌日 21:30 JST
        assert_eq!(
            game.calculate_next_update(utc(2026, 4, 22, 13, 0), &Phase::new_spring_main(1901, 4)),
            utc(2026, 4, 23, 12, 30)
        );
        // 撤退・調整フェイズ自体の期限は今までどおり 15 分後
        assert_eq!(
            game.calculate_next_update(utc(2026, 4, 22, 12, 30), &Phase::new_spring_retreat(1901, 1)),
            utc(2026, 4, 22, 12, 45)
        );
    }

    #[test]
    fn calculate_next_update_does_not_skip_a_day_when_sub_phases_cross_midnight() {
        let game = scheduled_normal_game_with_daily_update_time(23, 50);

        // 秋メインの期限 2026-04-22 23:50 JST → 秋撤退 2026-04-23 00:05 JST → 調整 00:20 JST
        // → 春メインは 2026-04-23 23:50 JST（14:50 UTC）。04-24 にはずれない
        assert_eq!(
            game.calculate_next_update(utc(2026, 4, 22, 15, 5), &Phase::new_spring_main(1901, 4)),
            utc(2026, 4, 23, 14, 50)
        );
        assert_eq!(
            game.calculate_next_update(utc(2026, 4, 22, 15, 20), &Phase::new_spring_main(1901, 4)),
            utc(2026, 4, 23, 14, 50)
        );
        // 撤退・調整なし（起点が毎日の更新時刻ちょうど）なら翌日
        assert_eq!(
            game.calculate_next_update(utc(2026, 4, 22, 14, 50), &Phase::new_spring_main(1901, 2)),
            utc(2026, 4, 23, 14, 50)
        );

        // 0:00 更新の卓は今までどおり（起点 0:30 → 翌日 0:00）
        let game = scheduled_normal_game_with_daily_update_time(0, 0);
        assert_eq!(
            game.calculate_next_update(utc(2026, 4, 22, 15, 30), &Phase::new_spring_main(1901, 4)),
            utc(2026, 4, 23, 15, 0)
        );
    }

    #[test]
    fn carry_daily_update_time_sets_time_of_next_update_for_scheduled_normal_main_phase() {
        let mut game = scheduled_normal_game_with_daily_update_time(0, 0);
        game.phases = vec![Phase::new_spring_main(1900, 0)];

        // 2026-11-28 21:30 JST = 12:30 UTC
        assert!(game.carry_daily_update_time(utc(2026, 11, 28, 12, 30)));
        assert_eq!(game.daily_update_time_jst(), "21:30");
        assert_eq!(game.regulation.first_period_hour, 0, "start hour must not change");
        assert_eq!(
            game.calculate_following_main_update(utc(2026, 11, 28, 12, 30)),
            Some(utc(2026, 11, 29, 12, 30))
        );

        // 日付だけを動かした（時:分が同じ）ときは変わらない
        assert!(!game.carry_daily_update_time(utc(2026, 11, 29, 12, 30)));
        assert_eq!(game.daily_update_time_jst(), "21:30");
    }

    #[test]
    fn carry_daily_update_time_ignores_short_consensus_and_non_main_phases() {
        let cases = [
            (ProgressMode::Scheduled, DurationType::Short, Phase::new_spring_main(1900, 0)),
            (ProgressMode::Consensus, DurationType::Normal, Phase::new_spring_main(1900, 0)),
            (ProgressMode::Scheduled, DurationType::Normal, Phase::new_debrief(1901, 1)),
            (
                ProgressMode::Scheduled,
                DurationType::Normal,
                Phase::new_spring_retreat(1901, 1),
            ),
            (ProgressMode::Scheduled, DurationType::Normal, Phase::new_ready()),
        ];
        for (progress_mode, duration_type, phase) in cases {
            let mut game =
                sample_game(Regulation::new(FaceType::Girls, progress_mode, duration_type, valid_date(), 0).expect("valid"));
            game.phases = vec![phase];

            assert!(!game.carry_daily_update_time(utc(2026, 11, 28, 12, 30)));
            assert_eq!(game.daily_update_time_jst(), "00:00");
        }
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
