// ============================================================================
// imports
// ============================================================================

use chrono::NaiveDate;
use chrono::NaiveTime;
use chrono::Timelike;
use std::fmt;

// ============================================================================
// definitions
// ============================================================================

///
/// 卓レギュレーションの構造体
///
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Regulation {
    pub(crate) face_type: FaceType,
    pub(crate) progress_mode: ProgressMode,
    pub(crate) duration_type: DurationType,
    pub(crate) start_date: NaiveDate,
    /// 開始時の更新時刻（JST、0〜23 時）。開始日時（`start_at`）の組み立てに使い、進行中は変えない
    pub(crate) first_period_hour: u8,
    /// 毎日の更新時刻（JST の時:分）。通常・定時進行の卓のメインフェイズの期限の計算に使う
    ///
    /// 作成時と開始日時の変更時は `first_period_hour` 時 0 分になり、
    /// 進行中に卓主が次回更新時刻を変えるとその時:分に変わる。
    pub(crate) daily_update_time: NaiveTime,
}

/// 卓レギュレーションの構造体の実装
impl Regulation {
    pub(crate) fn new(
        face_type: FaceType,
        progress_mode: ProgressMode,
        duration_type: DurationType,
        start_date: NaiveDate,
        first_period_hour: u8,
    ) -> Result<Self, RegulationError> {
        if !(0..24).contains(&first_period_hour) {
            return Err(RegulationError::FirstPeriodHourOutOfRange(first_period_hour));
        }

        Ok(Self {
            face_type,
            progress_mode,
            duration_type,
            start_date,
            first_period_hour,
            daily_update_time: NaiveTime::from_hms_opt(u32::from(first_period_hour), 0, 0)
                .expect("first_period_hour is validated above"),
        })
    }

    ///
    /// 毎日の更新時刻を、0 時からの経過分で返す（保存用）
    ///
    pub(crate) fn daily_update_minutes(&self) -> u16 {
        u16::try_from(self.daily_update_time.hour() * 60 + self.daily_update_time.minute())
            .expect("minutes of a day should fit in u16")
    }

    ///
    /// 毎日の更新時刻を、0 時からの経過分で設定する（保存値の復元用）
    ///
    pub(crate) fn with_daily_update_minutes(mut self, minutes: u16) -> Result<Self, RegulationError> {
        let time = NaiveTime::from_hms_opt(u32::from(minutes / 60), u32::from(minutes % 60), 0)
            .ok_or(RegulationError::DailyUpdateMinutesOutOfRange(minutes))?;
        self.daily_update_time = time;
        Ok(self)
    }
}

///
/// 卓レギュレーションの画像タイプの列挙体
///
/// - Girls: 娘
/// - Flags: 旗
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum FaceType {
    Girls = 1,
    Flags = 2,
}

/// 卓レギュレーションの画像タイプの列挙体の実装（TryFrom トレイト）
impl TryFrom<i32> for FaceType {
    type Error = RegulationError;

    fn try_from(value: i32) -> Result<Self, Self::Error> {
        match value {
            1 => Ok(FaceType::Girls),
            2 => Ok(FaceType::Flags),
            _ => Err(RegulationError::UnknownFaceType(value)),
        }
    }
}

///
/// 卓レギュレーションの進行モードの列挙体
///
/// - Scheduled: 定時進行
/// - Consensus: 参加者の合意で即時進行
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum ProgressMode {
    Scheduled = 1,
    Consensus = 2,
}

///
/// 卓レギュレーションの期間タイプの列挙体
///
/// - Short: 短期
/// - Normal: 通常期間
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum DurationType {
    Short = 1,
    Normal = 2,
}

/// 卓レギュレーションの進行モードの列挙体の実装（TryFrom トレイト）
impl TryFrom<i32> for ProgressMode {
    type Error = RegulationError;

    fn try_from(value: i32) -> Result<Self, Self::Error> {
        match value {
            1 => Ok(ProgressMode::Scheduled),
            2 => Ok(ProgressMode::Consensus),
            _ => Err(RegulationError::UnknownProgressMode(value)),
        }
    }
}

/// 卓レギュレーションの期間タイプの列挙体の実装
impl DurationType {
    ///
    /// メインフェイズの時間（分）を返却する
    ///
    pub(crate) const fn main_phase_minutes(self) -> u32 {
        match self {
            DurationType::Short => 30,
            DurationType::Normal => 60 * 24,
        }
    }

    ///
    /// 放置上限時間（分）を返却する
    ///
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) const fn idle_limit_minutes(self) -> u32 {
        match self {
            DurationType::Short => 60,
            DurationType::Normal => 60 * 24,
        }
    }

    ///
    /// 撤退調整フェイズの時間（分）を返却する
    ///
    pub(crate) const fn sub_phase_minutes(self) -> u32 {
        match self {
            DurationType::Short => 10,
            DurationType::Normal => 15,
        }
    }

    ///
    /// 感想戦フェイズの時間（分）を返却する
    ///
    pub(crate) const fn debrief_phase_minutes(self) -> u32 {
        match self {
            DurationType::Short | DurationType::Normal => 60 * 24,
        }
    }
}

/// 卓レギュレーションの期間タイプの列挙体の実装（TryFrom トレイト）
impl TryFrom<i32> for DurationType {
    type Error = RegulationError;

    fn try_from(value: i32) -> Result<Self, Self::Error> {
        match value {
            1 => Ok(DurationType::Short),
            2 => Ok(DurationType::Normal),
            _ => Err(RegulationError::UnknownDurationType(value)),
        }
    }
}

///
/// 卓レギュレーションのエラーの列挙体
///
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RegulationError {
    FirstPeriodHourOutOfRange(u8),
    DailyUpdateMinutesOutOfRange(u16),
    UnknownFaceType(i32),
    UnknownProgressMode(i32),
    UnknownDurationType(i32),
}

/// 卓レギュレーションのエラーの実装
impl fmt::Display for RegulationError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            RegulationError::FirstPeriodHourOutOfRange(v) => write!(f, "invalid first_period_hour: {}", v),
            RegulationError::DailyUpdateMinutesOutOfRange(v) => write!(f, "invalid daily_update_minutes: {}", v),
            RegulationError::UnknownFaceType(v) => write!(f, "invalid FaceType value: {}", v),
            RegulationError::UnknownProgressMode(v) => write!(f, "invalid ProgressMode value: {}", v),
            RegulationError::UnknownDurationType(v) => write!(f, "invalid DurationType value: {}", v),
        }
    }
}

// ============================================================================
// tests
// ============================================================================

#[cfg(test)]
mod tests {
    use super::*;
    fn valid_date() -> NaiveDate {
        NaiveDate::from_ymd_opt(2026, 4, 19).expect("valid date")
    }

    #[test]
    fn face_type_try_from_accepts_known_values() {
        assert_eq!(FaceType::try_from(1), Ok(FaceType::Girls));
        assert_eq!(FaceType::try_from(2), Ok(FaceType::Flags));
    }

    #[test]
    fn face_type_try_from_rejects_unknown_values() {
        assert_eq!(FaceType::try_from(0), Err(RegulationError::UnknownFaceType(0)));
        assert_eq!(FaceType::try_from(-1), Err(RegulationError::UnknownFaceType(-1)));
    }

    #[test]
    fn progress_mode_try_from_accepts_known_values() {
        assert_eq!(ProgressMode::try_from(1), Ok(ProgressMode::Scheduled));
        assert_eq!(ProgressMode::try_from(2), Ok(ProgressMode::Consensus));
    }

    #[test]
    fn progress_mode_try_from_rejects_unknown_values() {
        assert_eq!(ProgressMode::try_from(0), Err(RegulationError::UnknownProgressMode(0)));
        assert_eq!(ProgressMode::try_from(-1), Err(RegulationError::UnknownProgressMode(-1)));
    }

    #[test]
    fn duration_type_try_from_accepts_known_values() {
        assert_eq!(DurationType::try_from(1), Ok(DurationType::Short));
        assert_eq!(DurationType::try_from(2), Ok(DurationType::Normal));
    }

    #[test]
    fn duration_type_try_from_rejects_unknown_values() {
        assert_eq!(DurationType::try_from(0), Err(RegulationError::UnknownDurationType(0)));
        assert_eq!(DurationType::try_from(-1), Err(RegulationError::UnknownDurationType(-1)));
    }

    #[test]
    fn duration_type_phase_minutes() {
        assert_eq!(DurationType::Short.main_phase_minutes(), 30);
        assert_eq!(DurationType::Short.sub_phase_minutes(), 10);
        assert_eq!(DurationType::Short.debrief_phase_minutes(), 60 * 24);
        assert_eq!(DurationType::Normal.main_phase_minutes(), 60 * 24);
        assert_eq!(DurationType::Normal.sub_phase_minutes(), 15);
        assert_eq!(DurationType::Normal.debrief_phase_minutes(), 60 * 24);
    }

    #[test]
    fn duration_type_idle_limit_minutes() {
        assert_eq!(DurationType::Short.idle_limit_minutes(), 60);
        assert_eq!(DurationType::Normal.idle_limit_minutes(), 60 * 24);
    }

    #[test]
    fn regulation_new_accepts_hour_0_and_23() {
        let r0 = Regulation::new(FaceType::Girls, ProgressMode::Scheduled, DurationType::Short, valid_date(), 0)
            .expect("hour 0 should be valid");
        assert_eq!(r0.first_period_hour, 0);

        let r23 = Regulation::new(
            FaceType::Flags,
            ProgressMode::Consensus,
            DurationType::Normal,
            valid_date(),
            23,
        )
        .expect("hour 23 should be valid");
        assert_eq!(r23.first_period_hour, 23);
    }

    #[test]
    fn regulation_new_rejects_hour_24() {
        assert_eq!(
            Regulation::new(
                FaceType::Girls,
                ProgressMode::Scheduled,
                DurationType::Short,
                valid_date(),
                24,
            ),
            Err(RegulationError::FirstPeriodHourOutOfRange(24)),
        );
    }

    #[test]
    fn regulation_new_sets_daily_update_time_to_first_period_hour_on_the_hour() {
        let regulation = Regulation::new(
            FaceType::Girls,
            ProgressMode::Scheduled,
            DurationType::Normal,
            valid_date(),
            21,
        )
        .expect("valid regulation");

        assert_eq!(regulation.daily_update_time, NaiveTime::from_hms_opt(21, 0, 0).unwrap());
        assert_eq!(regulation.daily_update_minutes(), 21 * 60);
    }

    #[test]
    fn with_daily_update_minutes_keeps_first_period_hour_and_rejects_out_of_range() {
        let regulation = Regulation::new(
            FaceType::Girls,
            ProgressMode::Scheduled,
            DurationType::Normal,
            valid_date(),
            0,
        )
        .expect("valid regulation");

        let changed = regulation
            .with_daily_update_minutes(21 * 60 + 30)
            .expect("21:30 should be valid");
        assert_eq!(changed.first_period_hour, 0);
        assert_eq!(changed.daily_update_time, NaiveTime::from_hms_opt(21, 30, 0).unwrap());
        assert_eq!(changed.daily_update_minutes(), 21 * 60 + 30);

        assert_eq!(
            regulation.with_daily_update_minutes(24 * 60),
            Err(RegulationError::DailyUpdateMinutesOutOfRange(24 * 60)),
        );
    }
}
