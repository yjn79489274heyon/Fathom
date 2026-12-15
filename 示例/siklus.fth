# Pantau siklus — perulangan sah; jalur sederhana tidak pernah berulang.
graf orbit {
  alfa -> beta
  beta -> gamma
  gamma -> alfa
  alfa -> delta
  delta -> gamma
}

cetak "jejak dari alfa (kedalaman 3):"
jelajahi dari alfa kedalaman 3 {
  cetak simpul
}

cetak "rute sederhana alfa -> gamma:"
jalur dari alfa ke gamma {
  cetak jalur
}

cetak "sisi balik gamma -> alfa: " + teks(ada_sisi(orbit, gamma, alfa))
cetak "derajat keluar gamma: " + teks(derajat(orbit, gamma))
cetak "gamma menuju: " + teks(tetangga(orbit, gamma))
