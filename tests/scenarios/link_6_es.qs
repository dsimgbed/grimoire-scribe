# rust-only
# settings: status_mode=1
# settings: link_on=1
# env: GRIMOIRE_LANG=es GRIMOIRE_CHECK_FIT=1 GRIMOIRE_SIM_ADDRS=en0=192.168.0.20 GRIMOIRE_STATE={state}
# Link to Napture's sheets in Spanish (grimoire-link/2), every text checked to fit (GRIMOIRE_CHECK_FIT): Settings'
# three rows, the pairing card waiting, with its number, confirmed on the Kindle, paired and failed, Paired computers
# and Forget all's question, and the two questions a paired computer brings. The shots are the translators'.
wait 300
tap library settings
wait 300
shot 01-settings
tap library link.pair
wait 500
shot 02-waiting
link begin Portátil de Lucía
wait 1500
shot 03-number
tap library linkui.confirm
wait 300
expect linkui.phase is confirmed
shot 04-confirmed
link confirm
wait 300
expect linkui.phase is paired
shot 05-paired
tap library linkui.done
wait 300
tap library link.peers
wait 500
shot 06-peers
tap library linkui.forget-all
wait 500
shot 07-forget-all
tap library linkui.forget-all.no
wait 500
tap library linkui.done
wait 300
tap library link.pair
wait 500
link begin Otra computadora
wait 300
link confirm wrong
wait 300
expect linkui.phase is failed.mismatch
shot 08-mismatch
tap library linkui.done
wait 300
link pdf 4096 Planificador 2027.pdf
waitfor linkui.sheet is pdf
shot 09-pdf
wait 1200
tap library linkui.pdf.no
wait 300
link live
waitfor linkui.sheet is live
shot 10-live
quit
