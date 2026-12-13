# rust-only
# settings: status_mode=1
# env: GRIMOIRE_STATE={state}
# Settings > Paired computers (grimoire-link/2): reachable with Link to Napture off. Each computer has its row and its Forget;
# Forget forgets that one (a toast names it); Forget all asks first, Cancel keeps them, Forget all forgets every one,
# and the list then says none is paired. Done closes it.
wait 300
link peer Lucía’s MacBook
link peer Studio PC
expect linkui.link.peers is Lucía’s MacBook|Studio PC
tap library settings
wait 300
tap library link.peers
wait 500
expect linkui.sheet is peers
expect linkui.peers is Lucía’s MacBook|Studio PC
shot 01-two
tap library linkui.forget.0
wait 300
expect toast is Forgot Lucía’s MacBook.
expect linkui.peers is Studio PC
expect linkui.link.peers is Studio PC
link peer Desk Mini
wait 500
tap library linkui.forget-all
wait 500
expect linkui.sheet is forget-all
shot 02-ask
tap library linkui.forget-all.no
wait 500
expect linkui.sheet is peers
expect linkui.link.peers is Studio PC|Desk Mini
tap library linkui.forget-all
wait 500
tap library linkui.forget-all.yes
wait 300
expect toast is Every paired computer is forgotten.
expect linkui.sheet is peers
expect linkui.peers is
expect linkui.link.peers is
shot 03-none
wait 200
tap library linkui.done
wait 300
expect linkui.sheet is none
expect library.sheet is settings
quit
