# 卓一覧取得 API で、終わった卓の勝敗と最終シーズンを返す依頼

フロント（moe3-front-rr）の「終了した卓」の一覧（`GET /games?status=closed`）で、次のように出したい。

- ステータス：感想戦が終わってクローズしたあとも「単独勝利」「引き分け」のまま出す（今は「クローズ」）。
- シーズン：クローズした卓は「最終シーズン 1905 年秋」のように、最後に遊んだシーズンを出す（今は `season` が `null` で「開始前」と出てしまう）。

今の `GET /games` は、クローズすると `status` が `closed` になるだけで勝敗が分からない。
`season` も最終フェイズ（感想戦）から作っているので、感想戦中・クローズ済みの卓は `null` になる。

---

## 1. `GET /games` の各卓に `result` と `final_season` を足す【必須】

```json
{
  "game_uuid": "xxxxxxxx-xxxx-xxxx-xxxx-xxxxxxxxxxxx",
  "game_number": 29,
  "status": "closed",
  "season": null,
  "next_update_at": null,
  ...
  "result": "draw",
  "final_season": "1905 年秋"
}
```

| フィールド     | 型                          | 説明                                                                                       |
| -------------- | --------------------------- | ------------------------------------------------------------------------------------------ |
| `result`       | `"solo" \| "draw" \| null`  | 勝敗。感想戦中（`solo` / `draw`）とクローズ済み（`closed`）の卓だけ。それ以外は `null`     |
| `final_season` | `string \| null`            | 最後に遊んだシーズン（感想戦の直前のフェイズのシーズン。例: `"1905 年秋"`）。`result` と同じく、感想戦中とクローズ済みの卓だけ。それ以外は `null` |

- `final_season` の書式は `season` と同じ（`"1905 年春"` / `"1905 年秋"`）。調整フェイズで終わった場合は秋。
- 感想戦中の卓は `status` が `solo` / `draw` なので `result` はそれと同じ値になる。クローズ済みの卓で勝敗を知るのに使う。
- 既存の `season` の意味（現在のシーズン。感想戦・クローズ済みは `null`）は変えない。
- ステータス指定検索・ユーザー指定検索のどちらでも付ける。認証の有無にかかわらず返す。

### 実装のヒント（要確認）

- `game_progression_service.rs` の感想戦の終了（`is_debrief_closed`）で、`game.is_solo` / `game.is_draw` に新しい `PhaseContext` の値（おそらく `false`）を入れ直しているように見える。
  そうだとすると、クローズした時点で勝敗が消えているので、クローズのときは元の値を残すようにしてほしい。
- すでにクローズ済みの卓で勝敗が消えている場合は、最終盤面の補給都市数（`SOLO_SUPPLY_CENTER_THRESHOLD` 以上の国があれば単独勝利、なければ引き分け）から決めてよい。マイグレーションで埋めるか、一覧を作るときに求めるかはお任せ。
- `final_season` は、一覧の SQL で取っている最終フェイズの代わりに「感想戦を除いた最終フェイズ」の kind と year を取れば、`season_label_from_last_phase` がそのまま使えるはず。

## 2. ドキュメント

- `docs/api/games__get.md` の成功レスポンスの例と「ゲームオブジェクト」の表に `result` と `final_season` を足す。

## 3. テスト

- 進行中の卓は `result: null`、`final_season: null`。
- 感想戦中の卓（`solo` / `draw`）は、`result` が `status` と同じ値で、`final_season` が感想戦の直前のシーズン。
- 単独勝利で終わってクローズした卓は `status: "closed"`、`result: "solo"`。引き分けで終わってクローズした卓は `result: "draw"`。
- 春の撤退で終わった卓は `"<年> 年春"`、秋のメイン・撤退・調整で終わった卓は `"<年> 年秋"`。
- 中止の卓は `result: null`、`final_season: null`。
- ユーザー指定検索（`user` 指定）でも同じく入る。

---

## フロント側の対応（参考。先に実装済み、フィールドがなければ今までどおりに近い表示）

- `GameSummary` 型に `result` と `final_season` を足した（サーバー対応までは省略可にしてある）。
- ステータス：クローズした卓は `result` があればそのラベル（単独勝利・引き分け）を出す。
- シーズン：感想戦中は「感想戦」、クローズした卓は「最終シーズン <final_season>」（`final_season` がなければ「—」）。
- クローズした卓には「次回更新」を出さない。
