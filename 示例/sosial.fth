# Jaringan sosial — fungsi pengguna, perulangan, rekursi, dan penyaring.
graf kru {
  ada -> budi
  ada -> citra
  budi -> dewi
  citra -> dewi
  dewi -> eka
  eka -> ada
}

graf lab {
  lin -> omar
  lin -> priya
  omar -> priya
}

# Fungsi pengguna: menjumlahkan derajat keluar sepanjang daftar simpul.
fungsi total_derajat(g, daftar) {
  tetapkan i = 0
  tetapkan jumlah = 0
  selama i < panjang(daftar) {
    ubah jumlah = jumlah + derajat(g, daftar[i])
    ubah i = i + 1
  }
  kembalikan jumlah
}

# Rekursi: kedalaman rantai terpanjang yang bisa diikuti dari sebuah simpul.
fungsi kedalaman(g, simpul) {
  tetapkan anak = tetangga(g, simpul)
  jika panjang(anak) == 0 maka {
    kembalikan 0
  }
  kembalikan 1 + kedalaman(g, anak[0])
}

cetak "derajat kru ada: " + teks(derajat(kru, ada))
cetak "tetangga ada: " + teks(tetangga(kru, ada))
cetak "apakah eka -> ada? " + teks(ada_sisi(kru, eka, ada))
cetak "total derajat kru: " + teks(total_derajat(kru, ["ada", "budi", "dewi"]))
cetak "kedalaman lab dari lin: " + teks(kedalaman(lab, lin))

jelajahi dalam kru dari ada kedalaman 3 jika simpul != "dewi" maka {
  cetak "jangkau " + simpul
} lain {
  cetak "lewati " + simpul
}

jelajahi dalam lab dari lin kedalaman 2 {
  tetapkan label = "lab: " + simpul
  cetak label
}

jalur dalam kru dari ada ke eka {
  cetak jalur
}
