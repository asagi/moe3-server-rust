# 卓主の操作を、管理者も使えるようにする依頼

フロント（moe3-front-rr）で、管理者モード中の管理者（管理人の視点）が、どの卓でも卓主と同じ操作をできるようにした。
画面はもう出しているが、サーバーが卓主以外を `403 forbidden`（`"user is not the owner of this game"`）で断るため、管理者が押すとエラーになる。

盤面の編集（`ensure_board_editable`）と同じく、「卓主か、`is_admin` のユーザー」を通すようにしてほしい。

---

## 1. 管理者を通す API【必須】

| API                                          | 今の判定（`game_service.rs`） |
| -------------------------------------------- | ----------------------------- |
| `PUT /admin/games/{uuid}/comment`            | `set_comment`（卓主だけ）     |
| `PUT /admin/games/{uuid}/start`              | `set_start`（卓主だけ）       |
| `PUT /admin/games/{uuid}/next-update-at`     | `set_next_update_at`（卓主だけ） |
| `PUT /admin/games/{uuid}/draw-proposal`      | `set_draw_proposal`（卓主だけ） |
| `PUT /admin/games/{uuid}/progress-mode`      | `set_progress_mode`（卓主だけ） |

- 使える人：その卓の卓主か、`users.is_admin` が true のユーザー（卓に参加していなくてよい）。
  - 判定は `ensure_board_editable` と同じ：`is_owner || user.is_admin`。
  - ほかは今までどおり `403 forbidden`。message は `"user is neither the owner of this game nor an administrator"` にそろえる。
- 管理者の成り代わり（`X-Impersonate-User-Name`）中は、今までどおり成り代わり先のユーザーで判定する（成り代わり先が管理者でなければ、卓主のときだけ通る）。
- `X-Admin-View` の有無は見なくてよい（フロントは、管理者モード中で管理人の視点のときだけ画面を出す）。
- フェイズ・状態の条件（開戦前夜だけ・メインフェイズだけ・30 分より後など）と `phase_conflict` は、卓主と同じ。
- `set_draw_proposal` は、操作した人ではなく卓主の行（`is_owner`）の `is_accepting_draw` を比べて書き換える（今は「操作した卓主」の行で比べているので、管理者が操作したときは卓主の行を探し直す）。

## 2. システムメッセージ

- 今までどおり出す（`draw_proposed` / `draw_rescinded` / `progress_mode_changed` / 開始日時の変更など）。種類と値は変えない。
  - フロントは「卓主が講和を宣言しました」と出すが、管理者が代わりに操作した場合もこの文言のままでよい。

## 3. ドキュメント

- 上の 5 つの API の `docs/api/admin-games-*__put.md` の「使える人」を「卓主か管理者」に直す。

## 4. テスト

- 5 つの API それぞれに、
  - 卓に参加していない管理者が成功する。
  - 卓主でも管理者でもないユーザーが `403 forbidden` になる（今のテストがあればそのまま）。
- フェイズの条件を満たさないときは、管理者でも今までどおり断られる（1 つの API で確かめれば十分）。
