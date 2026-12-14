# root: z_sticker_defaults_1_fresh
# storage: 1
# rust-only
# The next start on z_sticker_defaults_1_fresh's data root (issue #470): the stickers that come with Grimoire were
# given, so none is written again: Eye, deleted there, does not come back, and the four left are as they were.
wait 300
expect storage.exists.grimoire/.default-stickers is 1
expect stickers.count is 4
expect storage.names.grimoire/stickers is Apple.qpg|Flower Pot.qpg|Fountain Pen.qpg|Guitar.qpg
