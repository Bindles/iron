def energy(nums)
  total = 0
  nums.each do |n|
    total += n * n
  end
  total
end
