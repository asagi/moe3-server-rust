# 卓一覧取得 API で、感想戦の卓（Solo・Draw）を closed に含める依頼

フロント（moe3-front-rr）の卓一覧で、感想戦に入った卓（Solo・Draw）を「稼働中の卓」ではなく「終了した卓」に出したい。
今は `status=active` が「Aborted・Closed 以外」なので、感想戦の卓は稼働中の卓に出ている。

フロントだけで振り分けると、ページングの件数（`total`）が合わなくなるので、API の絞り込みを変えてほしい。

---

## 1. `GET /games` の `status` の意味を変える【必須】

| 値        | 今                         | 変更後                                   |
| --------- | -------------------------- | ---------------------------------------- |
| `active`  | Aborted・Closed 以外すべて | Solo・Draw・Closed・Aborted 以外すべて   |
| `closed`  | Closed                     | Solo・Draw・Closed（感想戦の卓を含める） |
| `aborted` | Aborted                    | 変えない                                 |

`status_filter_condition`（`sqlite_game_repository.rs`）で言うと：

```rust
GameStatusFilter::Active => "g.status NOT IN ('solo', 'draw', 'closed', 'aborted')",
GameStatusFilter::Closed => "g.status IN ('solo', 'draw', 'closed')",
GameStatusFilter::Aborted => "g.status = 'aborted'",
```

- `user` を指定したとき（`find_paginated_by_user_uuid`）も同じ条件にする。
- レスポンスの各卓の `status` は今のまま（Solo・Draw は `finished`、クローズ済みは `closed`）。フロントは `finished` を見て感想戦中と分かる。
- 並び順は今のまま（卓番号の降順）。感想戦の卓とクローズ済みの卓を分けずに混ぜて並べてよい。
- 卓一覧以外（進行処理などの `NOT IN ('closed', 'aborted')`）は変えない。

## 2. ドキュメント

- `docs/api/games__get.md` の「`status` の受理値」の表を、上の変更後の意味に直す。

## 3. テスト

- 感想戦（Solo・Draw）の卓が `status=closed` で返り、`status=active` では返らない。
- `user` 指定のときも同じ。
- `total` も同じ条件で数える（ページ数がずれない）。

---

## フロント側の対応（参考）

- 稼働中の卓（`/games`）：感想戦の卓が出なくなる。フロントの変更はなし。
- 終了した卓（`/games/closed`）：感想戦の卓も出る。フロントの変更はなし（説明のコメントだけ直す）。
- マイページ：感想戦の卓は「参加中の卓」から「過去に参加した卓」に移る。
- 新しく卓を立てられるかの判定（参加中の卓に、感想戦より前の卓があるか）は、感想戦の卓をもともと「終わった」扱いにしているので、影響なし。
