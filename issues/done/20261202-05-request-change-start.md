# 開戦前夜に、開始日と更新時刻（時）を変えられるようにしてほしい依頼

フロント（moe3-front-rr）の卓主メニューで、開戦前夜（募集中・開始待ち）の間は、次回更新時刻の代わりに「開始日」と「更新時刻（0〜23 時）」を変えられるようにしたい。大もとの要望は「募集の期限を延ばしたい」。

今の `PUT /admin/games/:game_uuid/next-update-at` は、次回更新時刻（＝開始日時）だけを変え、レギュレーションの `start_date` と `first_period_hour` は作成時のまま残る。そのため、通常・定時進行の卓で開始の「時刻」を変えると、開始時刻と毎日の更新時刻がずれる。

> 例：`first_period_hour = 0` の卓の開始を 12/6 21:00 に変えると、1901 年春の期限は 12/7 0:00 になり、最初のメインフェイズが 3 時間しかない。

開始日と更新時刻をまとめて変える API を足して、このずれが起きないようにしてほしい。

項目ごとに「必須」「任意」を付けた。パス・フィールド名・エラーコードは案なので、サーバー側の命名規則に合わせて変えてよい。

---

## 前提（フロント側で決まっている仕様）

- 使えるのは、開戦前夜のフェイズの間（募集中 `preparing` と開始待ち `ready` の両方）。卓主だけ。
- 指定するのは、卓を作るときと同じ「開始日（`YYYY-MM-DD`）」と「更新時刻（`0`〜`23` の時）」。分は指定しない（常に 00 分）。
- 更新時刻を変えると、毎日の更新時刻（`first_period_hour`）も変わる。
- 開始日時は「現在時刻 + 30 分」より後でなければならない（卓を作るときと同じ決まり）。延長も前倒しもできる。
- フロントは、確定する前の確認の枠に「変更後の開始日時」と「1901 年春のメインフェイズの期限」を出す。

## 1. 開始日と更新時刻の変更 API【必須】

```text
PUT /admin/games/:game_uuid/start
```

```json
{ "start_date": "2026-12-06", "first_period_hour": 21, "dry_run": false }
```

- `start_date`（`string`、必須）：開始日（JST、`YYYY-MM-DD`）。
- `first_period_hour`（`integer`、必須）：更新時刻（JST、`0`〜`23`）。
- `dry_run`（`boolean`、任意。省略は `false`）：`true` なら検証と試算だけをして保存しない（システムメッセージも追記しない）。エラーは保存するときと同じに返す。

保存するときは、次の 3 つをまとめて変える。

- レギュレーションの `start_date` と `first_period_hour`
- 次回更新時刻 `next_update_at`（＝開始日時。`start_date` の `first_period_hour` 時 00 分、JST）

### 成功レスポンス

```json
{
  "game_uuid": "…",
  "start_at": "2026-12-06 21:00",
  "next_update_at": "2026-12-06 21:00",
  "following_update_at": "2026-12-07 21:00"
}
```

- `start_at`：変更後の開始日時（卓情報取得 API の `start_at` と同じ形）。
- `next_update_at`：変更後の次回更新時刻（開戦前夜なので `start_at` と同じ）。
- `following_update_at`：1901 年春のメインフェイズの期限。`Game::calculate_following_main_update` と同じく、変更後のレギュレーションで計算する（通常・定時進行なら、開始日の翌日の新しい `first_period_hour` 時）。

### エラー

| HTTP | code | 条件 |
| --- | --- | --- |
| 400 | `invalid_request` | 日付の形式不正、`first_period_hour` が範囲外など |
| 400 | `next_update_too_soon` | 開始日時が現在時刻 + 30 分以前（次回更新時刻の変更 API と同じコード） |
| 401 | `unauthorized` | アクセストークンが無効または未指定 |
| 403 | `forbidden` | 卓主以外、または開戦前夜以外 |
| 404 | `not_found` | 卓が存在しない |
| 500 | `repository_error` | DB 操作エラー |

- 今と同じ開始日・更新時刻なら、何もせずに成功する（30 分以内でもエラーにしない）。
- 排他制御は、次回更新時刻の変更 API と同じく `game_update_lock` を取る。

### システムメッセージ

- 開始日時が変わったら、今の `next_update_at_changed` と同じく全員に知らせる。
- 更新時刻（`first_period_hour`）が変わったことも分かるようにしてほしい【任意】。たとえば `params` に `first_period_hour` を足すか、新しい種類（`start_changed` など）にする。新しい種類にする場合は、フロントの出し分けのため、種類と `params` を `docs/api/games-game-uuid-logs-season__get.md` の表に載せること。

## 2. 開戦前夜では、次回更新時刻の変更 API を使えないようにする【必須】

- `PUT /admin/games/:game_uuid/next-update-at` の実行できるフェイズから `Ready` を外す（`403 forbidden`）。開戦前夜は 1 の API だけで変える。
- 時刻だけを変えて、上のずれを起こさないため。フロントは開戦前夜では 1 の API だけを使う。

## 3. ドキュメント

- 1 の API の説明を `docs/api/` に足し、`docs/api/index.md` の一覧に載せる。
- `docs/api/admin-games-next-update-at__put.md` の実行できるフェイズを直す。
- `docs/regulation.md` の「期限の延長」に、開戦前夜は開始日と更新時刻をまとめて変えることを書く。

## 4. テスト

- 募集中・開始待ちのどちらでも、開始日と更新時刻を変えられ、`start_date` / `first_period_hour` / `next_update_at` がそろって変わる。
- 開始日時が現在時刻 + 30 分以前ならエラーになる。今と同じなら成功する。
- 変更後、通常・定時進行の卓の 1901 年春の期限が、開始日の翌日の新しい更新時刻になる（`following_update_at` も同じ）。
- `dry_run` では保存されず、システムメッセージも追記されない。
- 開戦前夜以外（メインフェイズなど）では 403。
- 開戦前夜に `next-update-at` を呼ぶと 403。
